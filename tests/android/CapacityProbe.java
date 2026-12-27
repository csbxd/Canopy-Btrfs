// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.os.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.concurrent.atomic.AtomicReference;

/** Runs only inside the separate UI fixture. No private volume or root operations. */
public final class CapacityProbe extends Instrumentation {
    private Activity activity;
    private boolean measured;
    private SharedPreferences prefs;
    public void onCreate(Bundle b) {
        super.onCreate(b);
        start();
    }
    private void check(boolean value, String message) {
        if (!value)
            throw new AssertionError(message);
    }
    private void ui(Runnable action) {
        AtomicReference<Throwable> error = new AtomicReference<>();
        runOnMainSync(() -> {
            try {
                action.run();
            } catch (Throwable t) {
                error.set(t);
            }
        });
        if (error.get() != null)
            throw new AssertionError(error.get());
    }
    private ViewGroup root() {
        return activity.findViewById(android.R.id.content);
    }
    private void measure() {
        View v = root().getChildAt(0);
        if (v != null && (v.getWidth() == 0 || v.getHeight() == 0 || v.isLayoutRequested())) {
            android.util.DisplayMetrics m = activity.getResources().getDisplayMetrics();
            int exact = View.MeasureSpec.EXACTLY;
            measured = true;
            v.measure(View.MeasureSpec.makeMeasureSpec(m.widthPixels, exact),
                    View.MeasureSpec.makeMeasureSpec(m.heightPixels, exact));
            v.layout(0, 0, m.widthPixels, m.heightPixels);
        }
    }
    private View find(View view, String text) {
        if (text.equals(view.getContentDescription())
                || (view instanceof TextView && text.contentEquals(((TextView) view).getText())))
            return view;
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int n = 0; n < group.getChildCount(); n++) {
                View v = find(group.getChildAt(n), text);
                if (v != null)
                    return v;
            }
        }
        return null;
    }
    private View await(String title) throws Exception {
        AtomicReference<View> match = new AtomicReference<>();
        for (int i = 0; i < 100; i++) {
            waitForIdleSync();
            ui(() -> {
                measure();
                if (find(root(), "无法匹配本机布局") != null)
                    throw new AssertionError("profile mismatch");
                View v = find(root(), title);
                if (v != null && v.getWidth() > 0)
                    match.set(v);
            });
            if (match.get() != null)
                return match.get();
            Thread.sleep(60);
        }
        throw new IOException("Missing UI " + title);
    }
    private void click(String name) throws Exception {
        View v = await(name);
        ui(() -> check(v.isEnabled() && v.performClick(), "click " + name));
    }
    private void open() throws Exception {
        Intent i = new Intent(getTargetContext(), CapacityActivity.class)
                           .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        activity = startActivitySync(i);
        await("手机现状");
    }
    private void close() {
        ui(() -> activity.finish());
        waitForIdleSync();
        activity = null;
    }
    private void screenshot(String file) throws Exception {
        waitForIdleSync();
        AtomicReference<Bitmap> result = new AtomicReference<>();
        ui(() -> {
            measure();
            ViewGroup body = (ViewGroup) root().getChildAt(0);
            View page = ((ViewGroup) body.getChildAt(0)).getChildAt(0);
            Bitmap b = Bitmap.createBitmap(page.getWidth(), page.getHeight(), Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(b);
            body.getBackground().setBounds(0, 0, b.getWidth(), b.getHeight());
            body.getBackground().draw(canvas);
            page.draw(canvas);
            result.set(b);
        });
        Bitmap b = result.get();
        try (FileOutputStream stream = getTargetContext().openFileOutput(file, Context.MODE_PRIVATE)) {
            check(b.compress(Bitmap.CompressFormat.PNG, 100, stream), "png");
        } finally {
            b.recycle();
        }
    }
    private void drag(SeekBar bar, float fraction) {
        ui(() -> {
            long t = SystemClock.uptimeMillis();
            float left = bar.getPaddingLeft(), width = bar.getWidth() - left - bar.getPaddingRight();
            long at = t;
            for (int action :
                    new int[] {MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, MotionEvent.ACTION_UP}) {
                float x = left + width * (action == MotionEvent.ACTION_DOWN ? 0 : fraction);
                MotionEvent event = MotionEvent.obtain(t, at += 24L, action, x, bar.getHeight() / 2f, 0);
                try {
                    check(bar.dispatchTouchEvent(event), "drag");
                } finally {
                    event.recycle();
                }
            }
        });
    }
    private void manualEntry(int max) throws Exception {
        click("输入容量，当前 " + max + " GiB");
        waitForIdleSync();
        ui(() -> {
            for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                EditText input = (EditText) find(window, "Btrfs 容量整数");
                if (input == null)
                    continue;
                View submit = find(window, "预览");
                for (String n : new String[] {"", String.valueOf(max + 1), "99999999999999999"}) {
                    input.setText(n);
                    check(submit.performClick() && input.getError() != null, "invalid input " + n);
                }
                input.setText("317");
                check(submit.performClick(), "manual input");
                return;
            }
            throw new AssertionError("no input dialog");
        });
        await("618.87 GiB");
    }
    public void onStart() {
        Bundle result = new Bundle();
        int code = Activity.RESULT_CANCELED;
        try {
            Context ctx = getTargetContext();
            check(ctx.getPackageName().equals("io.github.csbxd.canopy.splitqa"), "fixture only");
            prefs = ctx.getSharedPreferences("capacity-draft-v1", Context.MODE_PRIVATE);
            final String key = "btrfsGiB";
            check(!prefs.contains(key), "require fresh fixture");
            open();
            SeekBar bar = (SeekBar) await("Btrfs 草案容量，单位 GiB");
            int max = bar.getMax();
            check(max > 512 && bar.getProgress() == 0, "range");
            await("935.87 GiB");
            check(!await("减少 1 GiB").isEnabled(), "floor");
            drag(bar, .52f);
            int moved = bar.getProgress();
            check(Math.abs(moved - .52f * max) < 2, "touch processing " + moved);
            drag(bar, 1f);
            check(bar.getProgress() == max && !await("增加 1 GiB").isEnabled(), "ceiling");
            manualEntry(max);
            click("分给 Btrfs 64 GiB");
            await("871.87 GiB");
            click("分给 Btrfs 128 GiB");
            await("807.87 GiB");
            click("分给 Btrfs 512 GiB");
            await("423.87 GiB");
            click("分给 Btrfs 256 GiB");
            await("679.87 GiB");
            click("增加 1 GiB");
            await("678.87 GiB");
            click("减少 1 GiB");
            await("679.87 GiB");
            check(!prefs.contains(key), "edits saved without request");
            click("保存草案");
            await("已保存到本机。实际分区未变化。");
            check(prefs.getInt(key, 0) == 256, "persist");
            close();
            open();
            await("已保存");
            await("679.87 GiB");
            screenshot("capacity.png");
            click("清除草案");
            await("保持现状。拖动滑块或点选容量，单位为 GiB。");
            check(!prefs.contains(key), "clear");
            close();
            check(prefs.edit().putInt(key, 999).commit(), "fixture");
            open();
            await("原容量超出当前范围，未自动修改草案。请重新选择后保存或清除。");
            check(prefs.getInt(key, 0) == 999, "silent clamping");
            click("清除草案");
            await("重置");
            close();
            check(!prefs.contains(key), "stale draft retained");
            check(!new File(ctx.getNoBackupFilesDir(), "canopy/volume.img").exists(), "unexpected image");
            result.putString("stream",
                    "PASS capacity preview, max=" + max + ", drag=" + moved
                            + (", typed=317, rejected=3, saved=256, reopened, cleared, stale, no image, "
                               + "explicitLayout=")
                            + measured);
            code = Activity.RESULT_OK;
        } catch (Throwable e) {
            result.putString("stream", "FAIL " + e.toString());
        } finally {
            if (activity != null)
                runOnMainSync(() -> activity.finish());
            finish(code, result);
        }
    }
}
