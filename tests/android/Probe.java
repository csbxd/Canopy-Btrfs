// SPDX-License-Identifier: GPL-2.0-only
// Built only into an isolated test application with a distinct package name.
package io.github.csbxd.canopy;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.database.Cursor;
import android.net.Uri;
import android.os.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.concurrent.atomic.*;
import org.json.*;

public final class Probe extends Instrumentation {
    static final String PACKAGE = "io.github.csbxd.canopy.fixture";
    // Fixture-only destination exercises the same content URI path as a
    // document picker. It has no exported endpoint and accepts four names.
    public static final class ArchiveTarget extends ContentProvider {
        public boolean onCreate() { return true; }
        public String getType(Uri uri) { return "application/octet-stream"; }
        public Cursor query(Uri uri, String[] fields, String where, String[] args, String order) {
            throw new UnsupportedOperationException();
        }
        public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
        public int update(Uri uri, ContentValues values, String where, String[] args) {
            throw new UnsupportedOperationException();
        }
        public int delete(Uri uri, String where, String[] args) { throw new UnsupportedOperationException(); }
        public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
            String path = uri.getPath();
            if (!"wt".equals(mode) || path == null || !path.matches("/v[12]-(full|delta)[.]btrfs"))
                throw new FileNotFoundException("unsupported fixture export");
            File root = new File(getContext().getFilesDir(), "streams");
            return ParcelFileDescriptor.open(new File(root, path.substring(1)),
                    ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_TRUNCATE
                            | ParcelFileDescriptor.MODE_WRITE_ONLY);
        }
    }
    private Activity a;
    private boolean explicitlyLaidOut;

    // With the screen asleep an activity can finish creating its view hierarchy
    // without a display traversal. Lay out only our own test view, with exact
    // display dimensions. Never wake or unlock a device to take a screenshot.
    private void measureFixture() {
        View container = ((ViewGroup) root()).getChildAt(0);
        if (container == null) return;
        View page = ((ViewGroup) container).getChildAt(0);
        if (page == null) return;
        if (page.getWidth() > 0 && page.getHeight() > 0 && !container.isLayoutRequested()) return;
        android.util.DisplayMetrics metrics = a.getResources().getDisplayMetrics();
        int width = metrics.widthPixels, height = metrics.heightPixels;
        if (width <= 0 || height <= 0) return;
        explicitlyLaidOut = true;
        container.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY));
        container.layout(0, 0, width, height);
    }
    private JSONObject step(Storage s, String... cmd) throws Exception {
        return s.doOp(Storage.PRIVATE, cmd);
    }
    private void require(boolean yes, String message) {
        if (!yes) throw new AssertionError(message);
    }
    public void onCreate(Bundle b) {
        super.onCreate(b);
        start();
    }
    private View find(View v, String text) {
        if (text.contentEquals(v.getContentDescription() == null ? "" : v.getContentDescription()))
            return v;
        if (v instanceof TextView && text.contentEquals(((TextView) v).getText())) return v;
        if (v instanceof ViewGroup) {
            ViewGroup g = (ViewGroup) v;
            for (int i = 0; i < g.getChildCount(); i++) {
                View t = find(g.getChildAt(i), text);
                if (t != null) return t;
            }
        }
        return null;
    }
    private View root() {
        return a.findViewById(android.R.id.content);
    }
    private View await(String title) throws Exception {
        AtomicReference<View> result = new AtomicReference<>();
        for (int attempt = 0; attempt < 120; attempt++) {
            waitForIdleSync();
            runOnMainSync(() -> {
                measureFixture();
                View found = find(root(), title);
                if (found != null && found.getWidth() > 0 && found.getHeight() > 0) result.set(found);
            });
            if (result.get() != null) return result.get();
            Thread.sleep(80);
        }
        AtomicReference<String> detail = new AtomicReference<>();
        runOnMainSync(() -> {
            View v = find(root(), title);
            ViewGroup shell = (ViewGroup) ((ViewGroup) root()).getChildAt(0);
            View tree = shell.getChildAt(0);
            detail.set("measured=" + explicitlyLaidOut + " page=" + tree.getWidth() + "x" + tree.getHeight()
                    + (v == null ? " not found" : " matched " + v.getWidth() + "x" + v.getHeight())
                    + " error=" + (find(root(), "操作未完成") != null));
        });
        throw new IOException("UI did not show " + title + " " + detail.get());
    }
    private void click(String name) throws Exception {
        View v = await(name);
        runOnMainSync(() -> {
            require(v.isClickable(), "Not clickable: " + name);
            v.performClick();
        });
        waitForIdleSync();
    }
    private void capture(String name, String title) throws Exception {
        await(title);
        waitForIdleSync();
        AtomicReference<Bitmap> image = new AtomicReference<>();
        runOnMainSync(() -> {
            // Render only the app's own view tree. No system bars, desktop,
            // notifications, accounts or content from a user's actual vault.
            ViewGroup shell = (ViewGroup) ((ViewGroup) root()).getChildAt(0);
            View content = shell.getChildAt(0);
            if (content.getWidth() <= 0 || content.getHeight() <= 0) return;
            Bitmap b =
                    Bitmap.createBitmap(content.getWidth(), content.getHeight(), Bitmap.Config.ARGB_8888);
            Canvas c = new Canvas(b);
            c.drawColor(a.getColor(R.color.launch));
            content.draw(c);
            image.set(b);
        });
        if (image.get() == null) throw new IOException("Activity layout not ready for " + name);
        File dir = new File(getTargetContext().getFilesDir(), "qa");
        if (!dir.isDirectory() && !dir.mkdir()) throw new IOException("output directory");
        try (FileOutputStream out = new FileOutputStream(new File(dir, name + ".png"))) {
            require(image.get().compress(Bitmap.CompressFormat.PNG, 100, out), "png");
        }
        image.get().recycle();
    }
    private void testSend(Storage storage, JSONObject base, Bundle result) throws Exception {
        String src = "构建日志.txt", copy = "日志副本.txt";
        step(storage, "clone-file", src, copy);
        JSONObject next = step(storage, "snapshot", "副本").getJSONArray("snapshots").getJSONObject(0);
        File directory = new File(getTargetContext().getFilesDir(), "streams");
        require(directory.mkdir(), "stream fixture directory");
        for (String version : new String[] {"v1", "v2"}) {
            for (boolean incremental : new boolean[] {false, true}) {
                String type = version + (incremental ? "-delta" : "-full");
                File output = new File(directory, type + ".btrfs");
                String[] args = incremental
                        ? new String[] {"send", version, next.getString("name"), next.getString("uuid"),
                                base.getString("name"), base.getString("uuid")}
                        : new String[] {"send", version, base.getString("name"), base.getString("uuid")};
                Uri uri = Uri.parse("content://" + PACKAGE + ".archive/" + output.getName());
                long count = storage.sendSnapshot(Storage.PRIVATE, uri, args);
                require(output.length() == count && count > 17, "incomplete " + type);
                result.putLong(type, count);
            }
        }
        require(result.getLong("v2-full") < result.getLong("v1-full")
                        && result.getLong("v2-delta") < result.getLong("v2-full"),
                "expected compressed and incremental streams");
        step(storage, "drop", next.getString("name"), next.getString("uuid"));
        step(storage, "remove", copy);
    }

    public void onStart() {
        Bundle result = new Bundle();
        int status = Activity.RESULT_CANCELED;
        Storage s = null;
        try {
            Context c = getTargetContext();
            require(PACKAGE.equals(c.getPackageName()),
                    "The fixture must never use the release data directory");
            require(!new File(c.getNoBackupFilesDir(), "canopy/volume.img").exists(),
                    "Use a fresh fixture install");
            s = new Storage(c);
            JSONObject first = step(s, "init");
            require(first.getLong("total") == 536870912, "seed size");
            JSONObject counters = first.getJSONObject("health");
            require(counters.getInt("sectorSize") == 4096 && counters.getInt("nodeSize") == 16384
                            && counters.getInt("nestedSubvolumes") == 0
                            && counters.getJSONObject("deviceErrors").getLong("corruption") == 0,
                    "device counters");
            JSONObject sample = step(s, "sample", "构建日志.txt");
            require(sample.getLong("encoded") == 4194304, "Zstd");
            JSONObject checkpoint = step(s, "snapshot", "编译前");
            JSONObject saved = checkpoint.getJSONArray("snapshots").getJSONObject(0);
            String before = saved.getString("name"), uuid = saved.getString("uuid");
            JSONObject marked = step(s, "keep", before, uuid, "on");
            require(marked.getJSONArray("snapshots").getJSONObject(0).getBoolean("kept"),
                    "keep state");
            try {
                step(s, "drop", before, uuid);
                throw new AssertionError("kept snapshot was deleted");
            } catch (IOException expected) {
                require(expected.getMessage().contains("保留"), "wrong keep error");
            }
            testSend(s, saved, result);
            step(s, "policy", "lzo");
            step(s, "sample", "内核测试记录.txt");
            step(s, "clone-file", "构建日志.txt", "日志副本.txt");
            step(s, "recompress", "日志副本.txt");
            step(s, "remove", "构建日志.txt");
            JSONObject changes = step(s, "compare", before, uuid).getJSONObject("comparison");
            require(changes.getJSONObject("counts").getInt("added") == 2
                            && changes.getJSONObject("counts").getInt("removed") == 1,
                    "snapshot comparison");
            JSONObject after = step(s, "recover-file", before, uuid, "构建日志.txt");
            require(after.getJSONArray("files").length() == 3, "reflink recovery");
            JSONObject restored = step(s, "restore", before, uuid);
            require(restored.getJSONArray("files").length() == 1
                            && restored.getString("policy").equals("zstd"),
                    "atomic restore");
            JSONObject grown = step(s, "grow", "1024");
            require(grown.getLong("total") == 1073741824, "grow");
            step(s, "policy", "none");
            step(s, "sample", "优化样本 1");
            step(s, "sample", "优化样本 2");
            JSONObject ready = step(s, "policy", "zstd");
            require(ready.getJSONObject("optimizationPlan").getInt("eligible") == 2,
                    "candidate count");
            JSONObject optimized = step(s, "optimize", ready.getString("uuid"),
                    ready.getString("generation"), "zstd");
            JSONObject resultBatch = optimized.getJSONObject("optimization");
            require(resultBatch.getInt("changed") == 2 && resultBatch.getLong("reducedReferences") > 0,
                    "compression batch");
            JSONObject undo = optimized.getJSONArray("snapshots").getJSONObject(0);
            JSONObject check = step(s, "compare", undo.getString("name"), undo.getString("uuid"));
            require(check.getJSONObject("comparison").getJSONObject("counts").getInt("storage") == 2,
                    "only storage should differ");
            result.putLong("batchBefore", resultBatch.getLong("beforeStored"));
            result.putLong("batchAfter", resultBatch.getLong("afterStored"));
            grown = step(s, "restore", before, uuid);
            for (int j = 0; j < grown.getJSONArray("snapshots").length(); j++) {
                JSONObject old = grown.getJSONArray("snapshots").getJSONObject(j);
                if (!old.getString("uuid").equals(uuid))
                    step(s, "drop", old.getString("name"), old.getString("uuid"));
            }
            step(s, "policy", "lzo");
            step(s, "sample", "系统跟踪.txt");
            step(s, "policy", "zstd");
            step(s, "snapshot", "驱动测试通过");
            step(s, "sample", "存储实验.txt");
            JSONObject complete = step(s, "snapshot", "更新前备份");
            JSONObject newest = complete.getJSONArray("snapshots").getJSONObject(0);
            JSONObject prior = complete.getJSONArray("snapshots").getJSONObject(1);
            JSONObject pair = step(s, "compare-pair", prior.getString("name"), prior.getString("uuid"),
                    newest.getString("name"), newest.getString("uuid")).getJSONObject("comparison");
            require(pair.getJSONObject("counts").getInt("added") == 1
                    && pair.getJSONObject("counts").getInt("same") == 2, "historical comparison");
            result.putString("pairCounts", pair.getJSONObject("counts").toString());
            JSONObject scan = step(s, "scrub").getJSONObject("scrub");
            require(scan.getBoolean("clean") && !scan.getBoolean("repairRequested")
                            && scan.getLong("dataBytes") > 0 && scan.getLong("treeBytes") > 0,
                    "read-only scrub");
            result.putString("counters", counters.toString());
            result.putString("scrub", scan.toString());
            Intent start = new Intent(c, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            a = startActivitySync(start);
            capture("overview", "3 个文件");
            click("文件");
            capture("files", "构建日志.txt");
            click("快照");
            capture("snapshots", "驱动测试通过");
            await("已保留");
            click("对比两份");
            await("1 项变化   ·   2 项未变");
            capture("pair", "交换两个快照");
            click("交换两个快照");
            await("选择起始快照 更新前备份  #" + newest.getLong("subvol"));
            await("已删除");
            click("返回快照");
            await("驱动测试通过");
            click("对比快照 编译前");
            capture("compare", "快照对比");
            await("2 项变化   ·   1 项未变");
            click("返回快照");
            await("驱动测试通过");
            click("设备");
            capture("device", "Btrfs 卷状态");
            await("校验卷 · Scrub");
            click("概览");
            await("透明压缩");
            result.putString("layout", explicitlyLaidOut ? "measured app view" : "display traversal");
            result.putString("canopy",
                    "PASS: private UID, snapshot protection, two-way comparison, native send v1/v2, batch compression, "
                    + "byte comparison, reflink, compression, restore, growth, "
                    + "device counters and scrub");
            status = Activity.RESULT_OK;
        } catch (Throwable e) {
            result.putString("canopy", "FAIL: " + e);
        } finally {
            if (a != null) runOnMainSync(a::finish);
            if (s != null) s.close();
            finish(status, result);
        }
    }
}
