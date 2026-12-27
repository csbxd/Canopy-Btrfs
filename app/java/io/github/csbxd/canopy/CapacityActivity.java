// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy;

import android.app.*;
import android.content.*;
import android.content.res.*;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.*;
import android.text.*;
import android.util.TypedValue;
import android.view.*;
import android.view.inputmethod.EditorInfo;
import android.widget.*;
import java.util.Locale;
import java.util.concurrent.*;
import org.json.*;

/**
 * Enter without a volume or Root. A verified module, matching identity, fresh
 * capacity check and an explicit confirmation are required for a handoff.
 */
public final class CapacityActivity extends Activity {
    private static final long GIB = 1L << 30;
    private static final String PREFS = "capacity-draft-v1", KEY = "btrfsGiB";
    private static final int MATCH = -1, WRAP = -2, READ = 0, SAVE = 1, CLEAR = 2;
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private LinearLayout root, page;
    private ScrollView scroll;
    private SeekBar slider;
    private TextView bValue, fValue, edit, remain, save, clear, less, more, status;
    private final TextView[] presets = new TextView[4];
    private final int[] stops = {64, 128, 256, 512};
    private int paper, panel, ink, sub, green, onGreen, soft, blue, sky, warn;
    private int selected = -1, saved;
    private boolean busy, stale;
    private Plan plan;
    private Dialog dialog;
    private AllocationBar bar;
    private TextView applyButton, verifyButton;

    // The native helper supplies every row. The slider never computes a boundary.
    private static final class Plan {
        final long total, used, available, reserve;
        final long[] f2fs, remaining;
        final int max, active, min;
        Plan(JSONObject input) throws JSONException {
            active = input.optInt("activeGiB", 0);
            min = active > 0 ? 1 : 0;
            if (!Build.MODEL.equals("RMX3701") || !Build.DISPLAY.equals(input.getString("profile"))
                    || !input.getString("mode").equals(active == 0 ? "preview-only" : "measured-prefix")
                    || input.getLong("stepBytes") != GIB)
                throw new JSONException("unmatched profile");
            total = input.getLong("physicalBytes");
            used = input.getLong("usedBytes");
            available = input.getLong("availableBytes");
            reserve = input.getLong("reserveBytes");
            long tail = input.getLong("tailBytes");
            JSONArray rows = input.getJSONArray("rows");
            max = rows.length() - 1;
            if (active < 0 || active > max || max < 0 || max > 1024 || total <= 0 || used < 0
                    || available < 0 || used > total - available || reserve <= 0 || tail < 0 || tail >= GIB)
                throw new JSONException("unusable statistics");
            f2fs = new long[max + 1];
            remaining = new long[max + 1];
            for (int i = 0; i <= max; i++) {
                JSONArray row = rows.getJSONArray(i);
                f2fs[i] = row.getLong(0);
                remaining[i] = row.getLong(1);
                if (f2fs[i] != total - i * GIB - (i == 0 ? 0 : tail) || f2fs[i] < used
                        || (i == active && remaining[i] != available)
                        || (i > active && remaining[i] < reserve)
                        || (i > 0 && remaining[i] >= remaining[i - 1]))
                    throw new JSONException("invalid preview");
            }
        }
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state != null)
            selected = state.getInt(KEY, -1);
        boolean dark = (getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK)
                == Configuration.UI_MODE_NIGHT_YES;
        paper = dark ? 0xff101715 : 0xfff4f6f1;
        panel = dark ? 0xff1b2522 : 0xffffffff;
        ink = dark ? 0xffedf7f0 : 0xff142d27;
        sub = dark ? 0xffafc1ba : 0xff52665f;
        green = dark ? 0xffa9e5bb : 0xff145d4e;
        onGreen = dark ? 0xff113b2f : 0xffffffff;
        soft = dark ? 0xff294037 : 0xffe4f0e8;
        blue = dark ? 0xff9cc7ff : 0xff2559a6;
        sky = dark ? 0xff22364e : 0xffeaf2ff;
        warn = dark ? 0xffffc5a4 : 0xff8e451f;
        root = stack(false);
        root.setBackgroundColor(paper);
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                Insets i = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return insets;
            });
        }
        setContentView(root);
        scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        root.addView(scroll, new LinearLayout.LayoutParams(MATCH, MATCH));
        page = stack(false);
        page.setPadding(dp(18), dp(6), dp(18), dp(28));
        scroll.addView(page, new ScrollView.LayoutParams(MATCH, WRAP));
        header();
        add(page, label("正在读取本机可用空间…", 14, sub, false), 18);
    }

    @Override
    protected void onResume() {
        super.onResume();
        refresh(READ);
    }
    @Override
    protected void onSaveInstanceState(Bundle out) {
        out.putInt(KEY, selected);
        super.onSaveInstanceState(out);
    }
    @Override
    protected void onDestroy() {
        if (dialog != null)
            dialog.dismiss();
        super.onDestroy();
    }
    private void refresh(int action) {
        if (busy)
            return;
        busy = true;
        if (plan != null)
            render();
        final int requested = selected;
        IO.execute(() -> {
            Storage storage = new Storage(this);
            try {
                Plan current = new Plan(storage.capacity());
                SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
                int previous = prefs.getInt(KEY, 0);
                boolean reset = action == CLEAR;
                boolean persist = action == SAVE && requested > 0 && requested <= current.max;
                boolean written = true;
                if (reset)
                    written = prefs.edit().remove(KEY).commit();
                else if (persist)
                    written = prefs.edit().putInt(KEY, requested).commit();
                int next = !written ? previous : reset ? 0 : persist ? requested : previous;
                boolean success = written;
                runOnUiThread(() -> {
                    if (isDestroyed() || isFinishing())
                        return;
                    plan = current;
                    saved = next;
                    selected = reset && success ? plan.active
                            : requested < 0     ? (saved > 0 ? saved : plan.active)
                                                : requested;
                    stale = selected > plan.max || selected < plan.min;
                    if (stale)
                        selected = plan.active;
                    busy = false;
                    layout();
                    if (!success) {
                        status.setTextColor(warn);
                        status.setText("草案写入失败，请检查本机存储空间。");
                    } else if (action != READ)
                        status.announceForAccessibility(status.getText());
                });
            } catch (Exception ignored) {
                runOnUiThread(() -> {
                    if (isDestroyed() || isFinishing())
                        return;
                    busy = false;
                    plan = null;
                    header();
                    add(page, label("无法匹配本机布局", 19, ink, true), 20);
                    add(page,
                            label("当前仅支持已采集的 RMX3701 16.0.5.1310、约 936 GiB 的 F2FS "
                                            + "布局。请确认系统版本与存储状态。没有更改已有草案。",
                                    14, sub, false),
                            10);
                    add(page, button("重新读取", () -> refresh(READ)), 16);
                });
            } finally {
                storage.close();
            }
        });
    }

    private void header() {
        page.removeAllViews();
        LinearLayout top = stack(true);
        TextView back = button("‹  返回", this::finish);
        paint(back, Color.TRANSPARENT, green);
        back.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
        back.setPadding(0, 0, dp(14), 0);
        top.addView(back);
        flex(top, new View(this), 0);
        TextView badge = label(plan != null && plan.active > 0 ? "双卷模式" : "仅预览", 12, green, true);
        badge.setBackground(round(soft, 10));
        badge.setPadding(dp(12), dp(5), dp(12), dp(5));
        top.addView(badge);
        add(page, top, 0);
        add(page, label("容量规划", 27, ink, true), 2);
    }

    private void layout() {
        header();
        add(page, label("RMX3701    /    userdata    ·    " + gib(plan.total), 13, sub, false), 5);
        if (plan.active > 0)
            add(page,
                    label("当前分配   Btrfs " + plan.active + " GiB    ·    F2FS "
                                    + gib(plan.f2fs[plan.active]),
                            13, green, true),
                    8);
        LinearLayout card = card();
        LinearLayout names = stack(true);
        flex(names, label("Btrfs", 14, blue, true), 0);
        flex(names, right("Android · F2FS", 14, green, true), 0);
        add(card, names, 0);
        LinearLayout values = stack(true);
        bValue = label("", 22, blue, true);
        fValue = right("", 22, green, true);
        for (TextView v : new TextView[] {bValue, fValue}) {
            v.setMaxLines(1);
            v.setAutoSizeTextTypeUniformWithConfiguration(11, 23, 1, TypedValue.COMPLEX_UNIT_SP);
            flex(values, v, 0);
        }
        add(card, values, 3);
        bar = new AllocationBar();
        LinearLayout.LayoutParams bp = new LinearLayout.LayoutParams(MATCH, dp(16));
        bp.topMargin = dp(12);
        card.addView(bar, bp);
        add(card, label("分给 Btrfs 的容量", 14, ink, true), 22);
        slider = new SeekBar(this);
        slider.setContentDescription("Btrfs 草案容量，单位 GiB");
        slider.setMax(plan.max);
        slider.setMin(plan.min);
        slider.setKeyProgressIncrement(1);
        slider.setThumbTintList(ColorStateList.valueOf(blue));
        slider.setProgressTintList(ColorStateList.valueOf(blue));
        slider.setProgressBackgroundTintList(ColorStateList.valueOf(sub));
        slider.setMinHeight(dp(48));
        slider.setProgress(selected);
        slider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            public void onStartTrackingTouch(SeekBar v) {
            }
            public void onStopTrackingTouch(SeekBar v) {
            }
            public void onProgressChanged(SeekBar v, int n, boolean fromUser) {
                if (fromUser)
                    choose(n);
            }
        });
        add(card, slider, 0);
        LinearLayout ends = stack(true);
        flex(ends, label(plan.min + " GiB", 12, sub, false), 0);
        flex(ends, right("上限估算  " + plan.max + " GiB", 12, sub, false), 0);
        add(card, ends, 0);
        LinearLayout controls = stack(true);
        less = button("−", () -> choose(selected - 1));
        more = button("＋", () -> choose(selected + 1));
        less.setContentDescription("减少 1 GiB");
        more.setContentDescription("增加 1 GiB");
        edit = button("", this::input);
        for (TextView v : new TextView[] {less, more}) {
            v.setMinWidth(dp(50));
            v.setTextSize(20);
        }
        controls.addView(less);
        flex(controls, edit, 8);
        gap(controls, 8);
        controls.addView(more);
        add(card, controls, 14);
        LinearLayout picks = stack(true);
        for (int i = 0; i < stops.length; i++) {
            final int n = stops[i];
            TextView t = button(String.valueOf(n), () -> choose(n));
            t.setContentDescription("分给 Btrfs " + n + " GiB");
            presets[i] = t;
            flex(picks, t, i == 0 ? 0 : 6);
        }
        add(card, picks, 8);
        remain = label("", 14, green, true);
        add(card, remain, 17);
        add(card,
                label("规划时为 Android 预留 " + plan.reserve / GIB
                                + " GiB 可用空间。能否缩容还需检查数据分布。",
                        12, sub, false),
                5);
        LinearLayout actions = stack(true);
        clear = button("清除草案", () -> refresh(CLEAR));
        save = button("保存草案", () -> refresh(SAVE));
        paint(save, green, onGreen);
        flex(actions, clear, 0);
        flex(actions, save, 8);
        add(card, actions, 15);
        status = label("", 13, sub, false);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        add(card, status, 10);

        applyButton = null;
        verifyButton = null;
        if (plan.active > 0) {
            applyButton = button("核对容量并调整", () -> readController(true));
            paint(applyButton, green, onGreen);
            applyButton.setFilterTouchesWhenObscured(true);
            add(card, applyButton, 12);
        }
        LinearLayout facts = card();
        add(facts, label("手机现状", 16, ink, true), 0);
        if (plan.active > 0) {
            add(facts,
                    label("Android /data 继续使用 F2FS。独立 Btrfs "
                                    + "卷只能在配套内核上使用。请勿直接更新系统或刷回原厂内核。",
                            13, warn, true),
                    8);
            verifyButton = button("核对本次启动和可用空间", () -> readController(false));
            add(facts, verifyButton, 10);
        } else
            add(facts, label("系统 /data 使用 F2FS，尚未划出 Btrfs。", 13, sub, false), 8);
        add(facts,
                label("F2FS 已用 " + gib(plan.used) + "   ·   可用 " + gib(plan.available), 13, ink, true),
                8);
        add(facts, label("保存草案只记住数字，不会分区、迁移文件或重启。", 13, sub, false), 10);
        add(facts, button("怎样保留两边的数据？", this::explain), 12);
        render();
    }

    private void choose(int n) {
        if (busy || plan == null || n < plan.min || n > plan.max)
            return;
        stale = false;
        selected = n;
        if (slider.getProgress() != n)
            slider.setProgress(n);
        render();
    }

    private void render() {
        bValue.setText(selected + " GiB");
        fValue.setText(gib(plan.f2fs[selected]));
        bar.invalidate();
        edit.setText("输入  ·  " + selected + " GiB");
        edit.setContentDescription("输入容量，当前 " + selected + " GiB");
        if (Build.VERSION.SDK_INT >= 30)
            slider.setStateDescription(selected + " GiB");
        enable(slider, plan.max > 0);
        enable(edit, plan.max > 0);
        enable(more, selected < plan.max);
        enable(less, selected > plan.min);
        if (verifyButton != null)
            enable(verifyButton, true);
        if (applyButton != null)
            enable(applyButton, selected != plan.active && !stale);
        for (int i = 0; i < stops.length; i++) {
            boolean active = selected == stops[i];
            if (presets[i].getTag() == null || presets[i].isSelected() != active) {
                paint(presets[i], active ? blue : sky, active ? paper : blue);
                presets[i].setSelected(active);
                presets[i].setTag(active);
            }
            enable(presets[i], stops[i] <= plan.max);
        }
        remain.setText("Android 预计可用  " + gib(plan.remaining[selected]));
        enable(save, selected > 0 && selected != saved);
        enable(clear, saved != 0 || selected != plan.active || stale);
        clear.setText(saved != 0 ? "清除草案" : "重置");
        save.setText(saved > 0 && saved == selected ? "已保存" : "保存草案");
        if (saved > 0 && saved == selected)
            save.setAlpha(.88f);
        boolean expired = stale || saved > plan.max || saved < 0;
        status.setTextColor(expired || plan.max == 0 ? warn : sub);
        if (busy)
            status.setText("正在复核空间…");
        else if (expired)
            status.setText("原容量超出当前范围，未自动修改草案。请重新选择后保存或清除。");
        else if (plan.max == 0)
            status.setText("当前可用空间不足，已停用分配。");
        else if (plan.active > 0 && selected == plan.active)
            status.setText("当前容量。拖动滑块预览，两卷核验通过后再确认。");
        else if (saved > 0 && saved == selected)
            status.setText("已保存到本机。实际分区未变化。");
        else if (saved > 0)
            status.setText("已保存 " + saved + " GiB，当前调整尚未保存。");
        else if (plan.active > 0)
            status.setText("正在预览。核对通过后需再次确认才会调整并重启。");
        else if (selected == 0)
            status.setText("保持现状。拖动滑块或点选容量，单位为 GiB。");
        else
            status.setText("仅保存容量数值，不会改分区或重启。");
    }

    private void explain() {
        if (plan != null && plan.active > 0) {
            showMessage("调整和恢复",
                    "先缩小交出空间的文件系统，复核真实尺寸，再记录新的边界。重启时内核选择两个不重叠的设备"
                            + "范围。机内控制器核对原有卷身份后才完成扩容。\n\n缩容可能耗时，空间不足、更新"
                              + "进行中、"
                            + "设备记录不一致时会停止。请另行备份重要数据。");
            return;
        }
        dialog = new AlertDialog.Builder(this)
                         .setTitle("双卷如何调整")
                         .setMessage("设想在同一块闪存上划出两个独立范围。Android 继续使用 F2FS，Btrfs "
                                 + "直接使用另一段闪存。\n\n"
                                 + "调大一侧时，先把另一侧的数据移出待释放范围。核对两边的文件系统和边界后"
                                 + "再扩容。快照占用或无法搬动的数据都可能阻止缩容。\n\n"
                                 + "只有已部署并通过机内核验的设备才能调整容量。这里仅提供预览。"
                                 + "独立卷不会自动继承 Android 的数据保护或存放现有应用。")
                         .setPositiveButton("知道了", null)
                         .show();
    }

    private void readController(boolean adjust) {
        if (busy || plan == null || plan.active == 0)
            return;
        final int was = plan.active, n = selected;
        busy = true;
        render();
        status.setText("正在核对引导记录和两个卷…");
        IO.execute(() -> {
            Storage s = new Storage(this);
            try {
                JSONObject receipt = s.doOp(Storage.CONTROL, "capacity-check");
                if (!"ready".equals(receipt.optString("status")) || receipt.getInt("active") != was
                        || receipt.getInt("checkpointPairs") != 2
                        || receipt.getInt("verifiedRecords") != 256)
                    throw new Exception("启动记录不完整，不能调整。");
                long sequence = receipt.getLong("sequence");
                long free = receipt.getLong("btrfsAvailableBytes");
                long room = receipt.getLong("androidAvailableBytes");
                if (adjust && n < was && free < (was - n + 1L) * GIB)
                    throw new Exception("Btrfs 剩余空间不足以缩到目标值并留出 1 GiB。请先检查文件和快照。");
                if (adjust && n > was && room < (n - was) * GIB + plan.reserve + (2L << 20))
                    throw new Exception("Android 的实时可用空间不足。请刷新后重选目标。");
                String action = receipt.optString("action");
                String operation = "f2fs-grown".equals(action) ? "F2FS 已扩容"
                        : "btrfs-grown".equals(action)         ? "Btrfs 已扩容"
                        : "initialized".equals(action)         ? "首次创建完成"
                        : "cancelled-untouched".equals(action) ? "已撤销未执行的变更"
                                                                 : "已重新挂载并核验";
                String summary = operation + "，开机后 "
                        + String.format(Locale.ROOT, "%.2f", receipt.getLong("uptimeMs") / 1000.0)
                        + " 秒完成。\n两份 F2FS 检查点有效，256 条 Btrfs 记录读回一致。"
                        + "\n\nBtrfs 可用 " + gib(free) + "\nAndroid 可用 " + gib(room) + "\n边界版本 "
                        + sequence;
                runOnUiThread(() -> {
                    if (isDestroyed() || isFinishing())
                        return;
                    busy = false;
                    render();
                    if (adjust && n != was && selected == n && plan.active == was)
                        confirmAdjustment(was, n, sequence);
                    else
                        showMessage("启动核验完成", summary);
                });
            } catch (Exception e) {
                failed(e);
            } finally {
                s.close();
            }
        });
    }

    private void confirmAdjustment(int was, int n, long sequence) {
        String details = "Btrfs    " + was + " → " + n + " GiB\nF2FS    " + gib(plan.f2fs[was]) + " → "
                + gib(plan.f2fs[n]) + "\n\n将先缩小 " + (n > was ? "F2FS" : "Btrfs")
                + "，写入容量边界并重启一次。请接通电源，提前备份两侧数据，期间不要强制重启。"
                + ("\n\n此布局依赖专用内核。原厂 Recovery、OTA 或更换内核可能导致数据丢失。独立卷不继承 "
                        + "Android 文件级加密。");
        AlertDialog d =
                new AlertDialog.Builder(this)
                        .setTitle("确认调整容量并重启？")
                        .setMessage(details)
                        .setNegativeButton("取消", null)
                        .setPositiveButton("调整并重启", (which, button) -> submit(was, n, sequence))
                        .create();
        dialog = d;
        d.show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setFilterTouchesWhenObscured(true);
    }

    private void submit(int old, int n, long sequence) {
        if (busy || plan == null || old != plan.active || n != selected || n == old || n <= 0
                || n > plan.max)
            return;
        busy = true;
        render();
        status.setText("正在调整容量。请保持供电，等待自动重启。");
        IO.execute(() -> {
            Storage s = new Storage(this);
            try {
                JSONObject result = s.doOp(Storage.CONTROL, "capacity-apply", String.valueOf(old),
                        String.valueOf(sequence), String.valueOf(n));
                if (!result.optString("status").equals("reboot-required"))
                    throw new Exception("没有收到已提交的边界记录，请核对卷状态。");
                getSharedPreferences(PREFS, MODE_PRIVATE).edit().remove(KEY).commit();
                s.doOp(Storage.CONTROL, "capacity-reboot", String.valueOf(result.getLong("sequence")));
                runOnUiThread(() -> {
                    if (!isDestroyed() && !isFinishing())
                        status.setText("已提交，正在等待系统重启。");
                });
            } catch (Exception e) {
                failed(e);
            } finally {
                s.close();
            }
        });
    }
    private void failed(Exception e) {
        runOnUiThread(() -> {
            if (isDestroyed() || isFinishing())
                return;
            busy = false;
            render();
            String detail = e.getMessage();
            if (detail == null || detail.isEmpty())
                detail = "未收到控制器响应。";
            status.setTextColor(warn);
            status.setText("请检查卷状态，避免重复提交。");
            showMessage("需要检查",
                    detail
                            + ("\n\n如果已经提交边界并提示等待重启，请正常重启手机后重新核验。不要进入原厂 "
                                    + "Recovery。"));
        });
    }
    private void showMessage(String title, String body) {
        dialog = new AlertDialog.Builder(this)
                         .setTitle(title)
                         .setMessage(body)
                         .setPositiveButton("知道了", null)
                         .show();
    }

    private void input() {
        if (busy || plan == null)
            return;
        EditText field = new EditText(this);
        field.setContentDescription("Btrfs 容量整数");
        field.setInputType(InputType.TYPE_CLASS_NUMBER);
        field.setImeOptions(EditorInfo.IME_ACTION_DONE);
        field.setHint(plan.min + " – " + plan.max);
        field.setText(String.valueOf(selected));
        field.selectAll();
        FrameLayout inset = new FrameLayout(this);
        inset.setPadding(dp(22), dp(8), dp(22), 0);
        inset.addView(field);
        AlertDialog d = new AlertDialog.Builder(this)
                                .setTitle("Btrfs 容量（GiB）")
                                .setMessage("可输入 " + plan.min + " 到 " + plan.max + " 的整数")
                                .setView(inset)
                                .setNegativeButton("取消", null)
                                .setPositiveButton("预览", null)
                                .create();
        dialog = d;
        d.setOnShowListener(event -> {
            d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
                int n = -1;
                try {
                    n = Integer.parseInt(field.getText().toString());
                } catch (NumberFormatException ignored) {
                }
                if (plan == null || busy) {
                    d.dismiss();
                    return;
                }
                if (n < plan.min || n > plan.max) {
                    field.setError("请输入 " + plan.min + " 到 " + plan.max + " 的整数");
                    return;
                }
                choose(n);
                d.dismiss();
            });
            field.requestFocus();
        });
        field.setOnEditorActionListener((v, action, event) -> {
            if (action != EditorInfo.IME_ACTION_DONE)
                return false;
            d.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
            return true;
        });
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        d.show();
    }

    private String gib(long bytes) {
        return String.format(Locale.ROOT, "%.2f GiB", (double) bytes / GIB);
    }
    private int dp(int n) {
        return Math.round(n * getResources().getDisplayMetrics().density);
    }
    private void enable(View v, boolean possible) {
        v.setEnabled(possible && !busy);
        v.setAlpha(v.isEnabled() ? 1f : .48f);
    }
    private GradientDrawable round(int color, int radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radius));
        return d;
    }
    private LinearLayout stack(boolean row) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(row ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        if (row) {
            box.setGravity(Gravity.CENTER_VERTICAL);
            box.setBaselineAligned(false);
        }
        return box;
    }
    private void add(LinearLayout box, View v, int top) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(MATCH, WRAP);
        params.topMargin = dp(top);
        box.addView(v, params);
    }
    private void flex(LinearLayout box, View v, int left) {
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, WRAP, 1);
        p.setMarginStart(dp(left));
        box.addView(v, p);
    }
    private void gap(LinearLayout box, int width) {
        box.addView(new Space(this), dp(width), 1);
    }
    private LinearLayout card() {
        LinearLayout c = stack(false);
        c.setBackground(round(panel, 21));
        c.setPadding(dp(16), dp(17), dp(16), dp(16));
        add(page, c, 16);
        return c;
    }
    private TextView label(String s, int sp, int color, boolean bold) {
        TextView v = new TextView(this);
        v.setText(s);
        v.setTextSize(sp);
        v.setTextColor(color);
        v.setIncludeFontPadding(false);
        if (bold)
            v.setTypeface(Typeface.DEFAULT_BOLD);
        v.setLineSpacing(dp(2), 1.03f);
        return v;
    }
    private TextView right(String s, int sp, int color, boolean bold) {
        TextView v = label(s, sp, color, bold);
        v.setGravity(Gravity.END);
        return v;
    }
    private void paint(TextView v, int background, int foreground) {
        v.setTextColor(foreground);
        v.setBackground(new RippleDrawable(
                ColorStateList.valueOf(0x337b978a), round(background, 14), round(Color.WHITE, 14)));
    }
    private TextView button(String title, Runnable click) {
        TextView t = new Button(this, null, android.R.attr.borderlessButtonStyle);
        t.setText(title);
        t.setAllCaps(false);
        t.setLetterSpacing(0);
        t.setTextSize(14);
        t.setIncludeFontPadding(false);
        t.setGravity(Gravity.CENTER);
        t.setMinWidth(0);
        t.setMinimumWidth(0);
        t.setMinimumHeight(dp(48));
        t.setMinHeight(dp(48));
        t.setPadding(dp(4), dp(7), dp(4), dp(7));
        t.setOnClickListener(v -> click.run());
        paint(t, soft, green);
        return t;
    }
    private final class AllocationBar extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();
        AllocationBar() {
            super(CapacityActivity.this);
        }
        @Override
        protected void onDraw(Canvas c) {
            if (plan == null)
                return;
            float w = getWidth(), h = getHeight(),
                  portion = w * (selected * GIB) / (plan.f2fs[selected] + selected * GIB);
            path.reset();
            path.addRoundRect(0, 0, w, h, h / 2, h / 2, Path.Direction.CW);
            int token = c.save();
            c.clipPath(path);
            c.drawColor(green);
            if (portion > 0) {
                paint.setColor(blue);
                c.drawRect(0, 0, portion, h, paint);
                paint.setColor(panel);
                c.drawRect(portion, 0, portion + dp(2), h, paint);
            }
            c.restoreToCount(token);
        }
    }
}
