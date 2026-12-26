// SPDX-License-Identifier: GPL-2.0-only
// Built only into an isolated test application with a distinct package name.
package io.github.csbxd.canopy;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.os.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.concurrent.atomic.*;
import org.json.*;

public final class Probe extends Instrumentation {
    static final String PACKAGE = "io.github.csbxd.canopy.fixture";
    private Activity a;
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
            runOnMainSync(() -> result.set(find(root(), title)));
            if (result.get() != null) return result.get();
            Thread.sleep(80);
        }
        throw new IOException("UI did not show " + title);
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
            Bitmap b =
                    Bitmap.createBitmap(content.getWidth(), content.getHeight(), Bitmap.Config.ARGB_8888);
            Canvas c = new Canvas(b);
            c.drawColor(a.getColor(R.color.launch));
            content.draw(c);
            image.set(b);
        });
        File dir = new File(getTargetContext().getFilesDir(), "qa");
        if (!dir.isDirectory() && !dir.mkdir()) throw new IOException("output directory");
        try (FileOutputStream out = new FileOutputStream(new File(dir, name + ".png"))) {
            require(image.get().compress(Bitmap.CompressFormat.PNG, 100, out), "png");
        }
        image.get().recycle();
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
            step(s, "snapshot", "更新前备份");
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
            result.putString("canopy",
                    "PASS: private UID, snapshots, byte comparison, reflink, compression, restore, growth, "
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
