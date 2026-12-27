// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import android.system.Os;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONArray;
import org.json.JSONObject;

/** Android IPC boundary. Business logic and every filesystem mutation live in Rust. */
final class Storage {
    static final int PRIVATE = 0, KERNEL = 1, SYSTEM = 2, POOL = 3, CONTROL = 4;
    static final String[] NAME = {"应用私有卷", "内核实验卷", "系统 /data", "闪存 Btrfs 卷"};
    static final long MAX = 96L << 20;
    private final Context context;
    private final File image;
    private final String helper, worker;
    private final ScheduledExecutorService timer = Executors.newSingleThreadScheduledExecutor();
    Storage(Context c) {
        context = c.getApplicationContext();
        image = new File(new File(context.getNoBackupFilesDir(), "canopy"), "volume.img");
        String root = context.getApplicationInfo().nativeLibraryDir;
        helper = root + "/libcanopy_kernel.so";
        worker = root + "/libcanopy_vault.so";
    }
    void close() {
        timer.shutdown();
    }
    JSONObject probe() {
        try {
            return new JSONObject(new String(call(-1, null, null, "probe"), StandardCharsets.UTF_8));
        } catch (Exception ex) {
            return new JSONObject();
        }
    }
    JSONObject capacity() throws Exception {
        return new JSONObject(new String(call(-2, null, null, "capacity"), StandardCharsets.UTF_8));
    }
    JSONObject doOp(int volume, String... cmd) throws Exception {
        return new JSONObject(new String(call(volume, null, null, cmd), StandardCharsets.UTF_8));
    }
    private static long pump(InputStream src, OutputStream dst, long limit) throws IOException {
        byte[] block = new byte[65536];
        long total = 0;
        for (int n; (n = src.read(block)) != -1;) {
            total += n;
            if (total > limit)
                throw new IOException(limit == MAX ? "文件过大，单个文件上限为 96 MiB。"
                                                   : "数据超出可用空间或通信上限。");
            dst.write(block, 0, n);
        }
        return total;
    }
    private static byte[] bytes(InputStream src, long max) throws IOException {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        pump(src, b, max);
        return b.toByteArray();
    }
    private byte[] call(int target, File input, File output, String... args) throws Exception {
        return execute(target, input, output, null, args);
    }
    long streamTo(int target, OutputStream sink, String... command) throws Exception {
        if (target == SYSTEM || sink == null || (command.length != 4 && command.length != 6)
                || !command[0].equals("send")
                || !(command[1].equals("v1") || command[1].equals("v2"))) {
            throw new IOException("仅支持独立卷的只读快照。");
        }
        byte[] count = execute(target, null, null, sink, command);
        return Long.parseLong(new String(count, StandardCharsets.US_ASCII));
    }
    long sendSnapshot(int target, Uri uri, String[] command) throws Exception {
        if (target == SYSTEM || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme()))
            throw new IOException("需要从系统选择器选择目标文件。");
        try (OutputStream file = context.getContentResolver().openOutputStream(uri, "wt")) {
            return streamTo(target, file, command);
        } catch (IOException failure) {
            throw new IOException(failure.getMessage() + " 导出未完成，请勿使用不完整的文件。", failure);
        }
    }
    private byte[] execute(int target, File input, File output, OutputStream stream, String... args)
            throws Exception {
        ProcessBuilder builder;
        JSONArray msg = new JSONArray();
        if (target == -1 || target == -2) {
            builder = new ProcessBuilder(helper, target == -1 ? "probe" : "capacity");
        } else if (target == POOL || target == CONTROL) {
            builder = new ProcessBuilder("su", "-c", "exec /data/adb/modules/canopy_dual/controller request");
            if (target == POOL) msg.put("pool");
        } else if (target == PRIVATE) {
            File parent = image.getParentFile();
            if (!parent.isDirectory() && !parent.mkdir()) throw new IOException("无法建立应用私有目录。");
            Os.chmod(parent.getAbsolutePath(), 0700);
            msg.put("vault");
            msg.put(image.getAbsolutePath());
            builder = new ProcessBuilder(worker, "request");
        } else {
            // Never interpolate a file name, snapshot label or JSON into su -c.
            if (!helper.matches("/data/(app|app-private)/[A-Za-z0-9._~=/+\\-]+"))
                throw new IOException("不支持的应用安装路径。");
            if (target != KERNEL && target != SYSTEM) throw new IOException("未知存储卷。");
            msg.put(target == KERNEL ? "kernel" : "data");
            builder = new ProcessBuilder("su", "-c", "exec '" + helper + "' request");
        }
        for (String a : args) msg.put(a);
        if (output != null) builder.redirectOutput(output);
        // Stderr is separate from data, particularly for exact binary exports.
        File error = File.createTempFile("operation", ".err", context.getCacheDir());
        builder.redirectError(error);
        final AtomicBoolean expired = new AtomicBoolean(false);
        Process process = null;
        ScheduledFuture<?> deadline = null;
        try {
            process = builder.start();
            final Process p = process;
            boolean scan = args.length > 0 && (args[0].equals("scrub") || args[0].equals("compare")
                    || args[0].equals("compare-pair") || args[0].equals("optimize"));
            deadline = timer.schedule(() -> {
                expired.set(true);
                p.destroyForcibly();
            }, stream != null ? 1800 : target == CONTROL ? 3600 : scan ? 480 : 120, TimeUnit.SECONDS);
            IOException sendError = null;
            try (OutputStream to = process.getOutputStream()) {
                if (target >= 0) {
                    to.write((msg.toString() + "\n").getBytes(StandardCharsets.UTF_8));
                    if (input != null) try (InputStream f = new FileInputStream(input)) {
                            pump(f, to, MAX);
                        }
                }
            } catch (IOException ex) {
                sendError = ex;
            }
            byte[] result;
            try (InputStream from = process.getInputStream()) {
                if (stream == null) {
                    result = output != null ? new byte[0] : bytes(from, 2L << 20);
                } else {
                    byte[] header = new byte[17];
                    int length = 0;
                    while (length < header.length) {
                        int read = from.read(header, length, header.length - length);
                        if (read == -1) break;
                        length += read;
                    }
                    if (length == 0) {
                        // Let the native error below explain an unsupported protocol.
                        result = new byte[0];
                    } else {
                        int version = "v1".equals(args[1]) ? 1 : 2;
                        if (length != 17 || !"btrfs-stream".equals(
                                    new String(header, 0, 12, StandardCharsets.US_ASCII))
                                || header[12] != 0 || header[13] != version || header[14] != 0
                                || header[15] != 0 || header[16] != 0) {
                            throw new IOException("快照流头部与所选协议不匹配。");
                        }
                        stream.write(header);
                        long count = header.length + pump(from, stream, 32L << 30);
                        stream.flush();
                        result = Long.toString(count).getBytes(StandardCharsets.US_ASCII);
                    }
                }
            }
            int rc = process.waitFor();
            if (expired.get()) throw new IOException("操作超时，请刷新后核对卷状态。");
            if (rc != 0) {
                String detail;
                try (FileInputStream log = new FileInputStream(error)) {
                    detail = new String(bytes(log, 65536), StandardCharsets.UTF_8)
                                     .trim()
                                     .replace("Canopy: ", "");
                }
                throw new IOException(explain(rc, detail, target));
            }
            if (sendError != null) throw sendError;
            if (stream != null && result.length == 0) throw new IOException("未收到快照流。");
            return result;
        } finally {
            if (deadline != null) deadline.cancel(false);
            if (process != null && process.isAlive()) process.destroyForcibly();
            error.delete();
        }
    }
    private static String explain(int code, String detail, int t) {
        String text = detail;
        if (t == POOL || t == CONTROL) {
            if (detail.contains("insufficient")) return "空闲空间不足，请先释放空间并检查快照。";
            if (detail.contains("stale") || detail.contains("pending"))
                return "边界或任务已变化。请重新核验本次启动结果，不要重复提交。";
            if (detail.contains("boot image") || detail.contains("kernel"))
                return "当前内核与登记镜像不符，已停止操作。";
            if (detail.contains("battery")) return "请充电到 50% 以上，并等电池温度正常后再试。";
            if (detail.contains("neverallow") || detail.contains("Permission denied")
                    || detail.contains("not found") || detail.isEmpty())
                return "无法连接双卷控制器。请确认模块已安装且 Canopy 已获 Root 授权。";
        }
        if (detail.contains("Btrfs send") && (detail.contains("os error 22")
                || detail.contains("os error 95") || detail.contains("os error 25")))
            text = "内核未接受此发送参数。使用 v2 时可选择兼容模式 v1 重试。";
        else if (detail.contains("volume changed since preview"))
            text = "卷内容或压缩策略已变化，请刷新后重新确认。";
        else if (detail.contains("without nested subvolumes"))
            text = "存在嵌套子卷或无法核实子卷边界，无法批量优化。";
        else if (detail.contains("snapshot marked to keep"))
            text = "该快照已标记保留。请先取消保留，再删除。";
        else if (detail.contains("os error 2)"))
            text = "目标已不存在，请刷新后重试。";
        else if (detail.contains("os error 17"))
            text = "名称已存在，请另选名称。";
        else if (detail.contains("os error 28"))
            text = "剩余空间不足，请先导出重要文件并清理不需要的快照。";
        else if (detail.contains("os error 116"))
            text = "快照标识已变化，请刷新后重试。";
        else if (detail.contains("os error 122"))
            text = "已达到本卷的文件或快照数量上限。";
        else if (detail.contains("kernel Btrfs driver"))
            text = "当前内核未提供 Btrfs。仍可使用应用私有卷。";
        else if (detail.contains("os error 19"))
            text = "系统 /data 不是 Btrfs，已拒绝操作。";
        else if (detail.contains("os error 27"))
            text = "单个文件上限为 96 MiB。";
        else if (detail.contains("os error 16"))
            text = "卷正忙，请稍后重试。";
        else if (t > 0 && (text.isEmpty() || text.toLowerCase().contains("denied")))
            text = "未获 Root 授权。仍可使用应用私有卷。";
        if (text.isEmpty()) text = "存储进程退出，状态码 " + code + "。";
        return text.length() > 400 ? text.substring(0, 400) : text;
    }
    String displayName(Uri uri) {
        try (Cursor c = context.getContentResolver().query(
                     uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) return c.getString(0);
        } catch (Exception ignored) {
        }
        return "导入文件";
    }
    JSONObject put(int target, Uri uri, String name, boolean replace) throws Exception {
        if (target == SYSTEM) throw new IOException("不可写入系统卷。");
        if (context.getCacheDir().getUsableSpace() < (32L << 20))
            throw new IOException("手机可用空间不足，无法暂存文件。");
        File temp = File.createTempFile("import", ".part", context.getCacheDir());
        try {
            long length;
            try (InputStream in = context.getContentResolver().openInputStream(uri);
                    FileOutputStream f = new FileOutputStream(temp)) {
                if (in == null) throw new IOException("无法读取所选文件。");
                long free = context.getCacheDir().getUsableSpace();
                length = pump(in, f, Math.min(MAX, Math.max(0, (free - (32L << 20)) / 2)));
            }
            String op = replace ? "replace" : "put";
            return new JSONObject(new String(
                    call(target, temp, null, op, name, Long.toString(length)), StandardCharsets.UTF_8));
        } finally {
            temp.delete();
        }
    }
    void export(int target, String view, String name, long length, Uri uri) throws Exception {
        if (target == SYSTEM) throw new IOException("不可导出系统数据。");
        File tmp = File.createTempFile("export", ".part", context.getCacheDir());
        try {
            call(target, null, tmp, "export", view, name);
            if (tmp.length() != length) throw new IOException("导出长度与目录记录不一致。");
            ContentResolver content = context.getContentResolver();
            try (InputStream in = new FileInputStream(tmp);
                    OutputStream out = content.openOutputStream(uri, "wt")) {
                if (out == null) throw new IOException("无法写入所选位置。");
                pump(in, out, MAX);
            }
        } finally {
            tmp.delete();
        }
    }
}
