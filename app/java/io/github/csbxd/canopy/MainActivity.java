// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy;

import android.app.*;
import android.content.*;
import android.content.res.*;
import android.graphics.*;
import android.graphics.drawable.*;
import android.net.Uri;
import android.os.*;
import android.system.*;
import android.text.*;
import android.util.TypedValue;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.text.*;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

/** Platform UI only. The native process owns all Btrfs operations. */
public final class MainActivity extends Activity {
    private static final int MATCH = -1, WRAP = -2, OPEN = 41, SAVE = 42, SEND = 43;
    private static final String CURRENT = "current";
    private static final String[] NAV = {"概览", "文件", "快照", "设备"};
    private static final String[] METHODS = {"zstd", "lzo", "zlib", "none"};
    private static final String[] TITLES = {"Zstd", "LZO", "Zlib", "默认"};
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final Handler ui = new Handler(Looper.getMainLooper());
    private Storage storage;
    private JSONObject state, device;
    private FrameLayout shell;
    private LinearLayout page, body, nav;
    private ScrollView scroll;
    private TextView notice;
    private int tab = 0, target = Storage.PRIVATE;
    private String view = CURRENT, error, exportName, exportView;
    private long exportSize;
    private String[] pendingStream;
    private int exportTarget, importTarget;
    private int deferredPicker;
    private Uri deferredUri;
    private boolean busy, dark, closed;
    private int paper, card, ink, muted, accent, accentText, tint, divider, alert;
    private float density;
    private int dp(float d) {
        return Math.round(d * density);
    }
    private int measuredPoolGiB() {
        if (!Build.MODEL.equals("RMX3701") || !Build.DISPLAY.equals("RMX3701_16.0.5.1310(EX01)")) return 0;
        try{
            StatFs fs=new StatFs("/data");
            long diff=245332751L-fs.getBlockCountLong()-512;
            long k=diff >>> 18;
            if (fs.getBlockSizeLong()==4096 && (diff & 262143L)==0 && k>=1 && k<=883)return (int)k;
        }catch(Exception ignored){}
        return 0;
    }
    private boolean live() {
        return target == Storage.SYSTEM;
    }
    private boolean history() {
        return !view.equals(CURRENT);
    }
    private String viewName() {
        if (history())
            for (int i = 0; i < snaps().length(); i++) {
                JSONObject s = snaps().optJSONObject(i);
                if (view.equals(s.optString("name"))) return snapTitle(s);
            }
        return Storage.NAME[target];
    }
    private String pretty(String m) {
        for (int i = 0; i < METHODS.length; i++)
            if (METHODS[i].equals(m)) return TITLES[i];
        return m;
    }
    private JSONArray snaps() {
        return state == null ? new JSONArray() : state.optJSONArray("snapshots");
    }
    private JSONArray files() {
        return state == null ? new JSONArray() : state.optJSONArray("files");
    }
    private String size(long bytes) {
        if (bytes < 1024) return bytes + " B";
        int p = 0;
        double n = bytes;
        while (n >= 1024 && p < 4) {
            n /= 1024;
            p++;
        }
        return String.format(Locale.ROOT, Math.abs(n - Math.rint(n)) < .045 ? "%.0f %s" : "%.1f %s", n,
                new String[] {"B", "KiB", "MiB", "GiB", "TiB"}[p]);
    }
    private String date(long ms) {
        if (ms < 946684800000L) return "时间未知";
        return new SimpleDateFormat("yyyy.MM.dd   HH:mm", Locale.CHINA).format(new Date(ms));
    }
    private String snapTitle(JSONObject s) {
        String t = s.optString("label").trim();
        return t.isEmpty() ? "快照 #" + s.optLong("subvol") : t;
    }
    private void colors() {
        dark = (getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK)
                == Configuration.UI_MODE_NIGHT_YES;
        paper = dark ? 0xff101715 : 0xfff4f6f1;
        card = dark ? 0xff1b2522 : Color.WHITE;
        ink = dark ? 0xffeef8f1 : 0xff172e29;
        muted = dark ? 0xffa8bdb5 : 0xff566962;
        accent = dark ? 0xffa9e5bb : 0xff155d4d;
        accentText = dark ? 0xff113b2f : Color.WHITE;
        tint = dark ? 0xff294037 : 0xffe3f0e8;
        divider = dark ? 0xff303e38 : 0xffe2e9e3;
        alert = dark ? 0xffffb5ac : 0xffac372f;
    }
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        density = getResources().getDisplayMetrics().density;
        colors();
        storage = new Storage(this);
        if (saved != null) {
            tab = saved.getInt("tab", 0);
            exportName = saved.getString("file");
            pendingStream = saved.getStringArray("sendArgs");
            exportView = saved.getString("view");
            exportSize = saved.getLong("length");
            exportTarget = saved.getInt("volume");
            importTarget = saved.getInt("importTarget");
        }
        shell = new FrameLayout(this);
        shell.setBackgroundColor(paper);
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            shell.setOnApplyWindowInsetsListener((v, insets) -> {
                Insets i = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return insets;
            });
        }
        setContentView(shell);
        if (measuredPoolGiB()>0) {
            tab=3;
            target=Storage.POOL;
            drawPage();
            io.execute(() -> {
                JSONObject probe=storage.probe();
                try {
                    if (storage.capacity().optInt("activeGiB") > 0) probe.put("fs","f2fs");
                } catch (Exception ignored) {}
                ui.post(() -> {
                    if (closed || isFinishing()) return;
                    device=probe;
                    if(tab==3 && state==null && !busy) drawPage();
                });
            });
            return;
        }
        drawPage();
        operate("正在打开私有卷", Storage.PRIVATE, tab, () -> {
            device = storage.probe();
            return storage.doOp(Storage.PRIVATE, "init");
        }, null);
    }
    protected void onSaveInstanceState(Bundle b) {
        b.putInt("tab", tab);
        b.putString("file", exportName);
        b.putStringArray("sendArgs", pendingStream);
        b.putString("view", exportView);
        b.putLong("length", exportSize);
        b.putInt("volume", exportTarget);
        b.putInt("importTarget", importTarget);
        super.onSaveInstanceState(b);
    }
    public void onConfigurationChanged(Configuration c) {
        super.onConfigurationChanged(c);
        density = getResources().getDisplayMetrics().density;
        colors();
        shell.setBackgroundColor(paper);
        drawPage();
    }
    protected void onDestroy() {
        closed = true;
        io.execute(storage::close);
        io.shutdown();
        super.onDestroy();
    }
    public void onBackPressed() {
        if (busy) {
            message("正在同步，请稍候");
            return;
        }
        if (history()) {
            select(2);
            return;
        }
        if (tab != 0) {
            select(0);
            return;
        }
        super.onBackPressed();
    }
    private GradientDrawable curve(int c, float radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(c);
        d.setCornerRadius(dp(radius));
        return d;
    }
    private void click(View v, int color, float radius, Runnable action) {
        v.setBackground(new RippleDrawable(ColorStateList.valueOf(dark ? 0x2affffff : 0x21175f4b),
                curve(color, radius), curve(Color.WHITE, radius)));
        v.setFocusable(true);
        v.setClickable(true);
        v.setOnClickListener(x -> {
            if (!busy) action.run();
        });
    }
    private LinearLayout box(boolean horizontal) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(horizontal ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        if (horizontal) b.setGravity(Gravity.CENTER_VERTICAL);
        return b;
    }
    private void add(LinearLayout p, View v, int w, int h, float wt, int top) {
        LinearLayout.LayoutParams a = new LinearLayout.LayoutParams(w, h, wt);
        a.topMargin = dp(top);
        p.addView(v, a);
    }
    private void add(LinearLayout p, View v, int top) {
        add(p, v, MATCH, WRAP, 0, top);
    }
    private void flex(LinearLayout p, View v) {
        add(p, v, 0, WRAP, 1, 0);
    }
    private void fit(LinearLayout p, View v) {
        add(p, v, WRAP, WRAP, 0, 0);
    }
    private void gap(LinearLayout p, int n) {
        add(p, new View(this), dp(n), 1, 0, 0);
    }
    private void pad(View v, int h, int y) {
        v.setPadding(dp(h), dp(y), dp(h), dp(y));
    }
    private TextView text(String s, float sp, int color, boolean bold) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTextColor(color);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTypeface(Typeface.create("sans-serif", bold ? Typeface.BOLD : Typeface.NORMAL));
        t.setIncludeFontPadding(false);
        t.setLineSpacing(dp(1.5f), 1.04f);
        if (sp >= 19) t.setLetterSpacing(-.025f);
        return t;
    }
    private TextView line(String s, float sp, int color, boolean bold) {
        TextView t = text(s, sp, color, bold);
        t.setMaxLines(1);
        t.setEllipsize(TextUtils.TruncateAt.END);
        return t;
    }
    private TextView badge(String s) {
        TextView t = text(s, 11, accent, true);
        pad(t, 9, 5);
        t.setBackground(curve(tint, 9));
        return t;
    }
    private ImageView icon(int kind, int color, int size) {
        ImageView image = new ImageView(this);
        image.setImageDrawable(new Art(kind, color, dp(size)));
        image.setScaleType(ImageView.ScaleType.CENTER);
        return image;
    }
    private View iconButton(int kind, String label, Runnable action) {
        ImageView v = icon(kind, ink, 21);
        v.setContentDescription(label);
        v.setMinimumWidth(dp(43));
        v.setMinimumHeight(dp(44));
        click(v, Color.TRANSPARENT, 20, action);
        return v;
    }
    private TextView button(String label, int kind, boolean primary, Runnable action) {
        int fg = primary ? accentText : accent;
        TextView t = text(label, 14, fg, true);
        t.setGravity(Gravity.CENTER);
        t.setMinHeight(dp(47));
        pad(t, 12, 9);
        if (kind >= 0) {
            t.setCompoundDrawablesRelativeWithIntrinsicBounds(new Art(kind, fg, dp(18)), null, null, null);
            t.setCompoundDrawablePadding(dp(6));
        }
        click(t, primary ? accent : tint, 15, action);
        return t;
    }
    private TextView link(String s, Runnable action) {
        TextView t = text(s, 13, accent, true);
        pad(t, 6, 8);
        t.setGravity(Gravity.CENTER);
        t.setMinHeight(dp(40));
        click(t, Color.TRANSPARENT, 12, action);
        return t;
    }
    private LinearLayout panel(int top) {
        LinearLayout b = box(false);
        b.setBackground(curve(card, 20));
        pad(b, 17, 16);
        add(body, b, top);
        return b;
    }
    private void rule(LinearLayout p, int top) {
        View r = new View(this);
        r.setBackgroundColor(divider);
        add(p, r, MATCH, 1, 0, top);
    }
    private void heading(String title, String desc) {
        add(body, text(title, 26, ink, true), 4);
        add(body, text(desc, 13, muted, false), 6);
    }
    private LinearLayout rowTitle(LinearLayout p, String title, int glyph) {
        LinearLayout r = box(true);
        add(p, r, 0);
        if (glyph >= 0) {
            fit(r, icon(glyph, accent, 20));
            gap(r, 8);
        }
        flex(r, text(title, 16, ink, true));
        return r;
    }
    private void pair(LinearLayout p, String key, String value, int color) {
        LinearLayout r = box(true);
        TextView k = text(key, 13, muted, false), v = text(value, 13, color, true);
        v.setGravity(Gravity.END);
        add(r, k, 0, WRAP, 0.93f, 0);
        add(r, v, 0, WRAP, 1.35f, 0);
        add(p, r, 13);
    }
    private void info(String s) {
        new AlertDialog.Builder(this)
                .setTitle("关于 Canopy")
                .setMessage(s)
                .setPositiveButton("知道了", null)
                .show();
    }
    private void help() {
        info("默认私有卷使用 Linux 6.18 的 Btrfs 实现，运行在应用进程中。它只管理导入的文件，不接管系统 "
                + "/data。\n\n快照与原文件共用存储介质。卸载应用、清除数据或损坏镜像都可能导致私有卷丢失，"
                  + "请另"
                + "外导出重要文件。\n\n透明压缩只应用于新建文件，实际效果随内容变化。区段占用按文件求和，可"
                  + "能"
                + "重复计算共享区段。它不含元数据，也不等于删除快照能释放的空间。\n\nCanopy 0.6.1  ·  "
                + "GPL-2.0-only\ngithub.com/csbxd/Canopy-Btrfs");
    }
    private void drawPage() {
        if (closed) return;
        shell.removeAllViews();
        page = box(false);
        FrameLayout.LayoutParams layout = new FrameLayout.LayoutParams(
                Math.min(dp(660), getResources().getDisplayMetrics().widthPixels), MATCH,
                Gravity.CENTER_HORIZONTAL);
        if (getResources().getDisplayMetrics().widthPixels <= dp(660)) layout.width = MATCH;
        shell.addView(page, layout);
        LinearLayout bar = box(true);
        bar.setPadding(dp(19), dp(6), dp(10), dp(6));
        ImageView logo = new ImageView(this);
        logo.setBackground(curve(0xff13483d, 11));
        logo.setImageResource(R.drawable.canopy_mark);
        logo.setScaleType(ImageView.ScaleType.CENTER_CROP);
        logo.setClipToOutline(true);
        add(bar, logo, dp(34), dp(34), 0, 0);
        gap(bar, 9);
        TextView name = text("Canopy", 21, ink, true);
        name.setLetterSpacing(-.04f);
        flex(bar, name);
        fit(bar, iconButton(Art.REFRESH, "刷新状态", this::refresh));
        fit(bar, iconButton(Art.HELP, "帮助", this::help));
        add(page, bar, 0);
        notice = text("正在同步…", 13, accent, true);
        pad(notice, 18, 8);
        notice.setBackgroundColor(tint);
        notice.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        notice.setVisibility(busy ? View.VISIBLE : View.GONE);
        add(page, notice, 0);
        scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setVerticalScrollBarEnabled(false);
        body = box(false);
        body.setPadding(dp(17), dp(6), dp(17), dp(20));
        scroll.addView(body, new ScrollView.LayoutParams(MATCH, WRAP));
        add(page, scroll, MATCH, 0, 1, 0);
        if (error != null) {
            LinearLayout warning = panel(4);
            add(warning, text("操作未完成", 16, alert, true), 0);
            add(warning, text(error, 13, ink, false), 8);
            add(warning, button("重新读取", Art.REFRESH, false, this::refresh), 12);
        }
        if (tab == 3)
            devicePage();
        else if (state == null) {
            if (error == null) {
                LinearLayout b = panel(12);
                add(b, text(target==Storage.POOL ? "正在连接闪存 Btrfs 卷" : "正在打开 Btrfs 私有卷", 17, ink, true), 0);
                if(target!=Storage.POOL)add(b, text("首次打开会建立一个 512 MiB 稀疏镜像，按实际写入占用空间。", 14, muted, false),
                        9);
            }
        } else if (tab == 0)
            homePage();
        else if (tab == 1)
            filesPage();
        else
            snapshotsPage();
        rule(page, 0);
        nav = box(true);
        nav.setBackgroundColor(card);
        pad(nav, 5, 4);
        add(page, nav, 0);
        for (int i = 0; i < 4; i++) {
            final int index = i;
            int fg = i == tab ? accent : muted;
            LinearLayout cell = box(false);
            cell.setGravity(Gravity.CENTER);
            pad(cell, 2, 3);
            ImageView img = icon(i, fg, 21);
            if (tab == i) img.setBackground(curve(tint, 14));
            add(cell, img, dp(54), dp(29), 0, 0);
            add(cell, text(NAV[i], 11, fg, i == tab), WRAP, WRAP, 0, 3);
            cell.setSelected(i == tab);
            cell.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            cell.setContentDescription(NAV[i]);
            click(cell, Color.TRANSPARENT, 15, () -> select(index));
            flex(nav, cell);
        }
    }
    private void homePage() {
        long available = state.optLong("available"), total = state.optLong("total");
        LinearLayout hero = box(false);
        hero.setBackground(new Art.Rings(density));
        pad(hero, 20, 15);
        LinearLayout head = box(true);
        fit(head, icon(Art.STACK, 0xffd2f6b3, 19));
        gap(head, 8);
        fit(head, text(Storage.NAME[target], 15, Color.WHITE, true));
        gap(head, 8);
        TextView tag = text("BTRFS", 10, 0xffd0f7cc, true);
        tag.setLetterSpacing(.07f);
        pad(tag, 7, 4);
        tag.setBackground(curve(0x24ffffff, 8));
        fit(head, tag);
        add(hero, head, 0);
        add(hero, text("卷内可用空间", 12, 0xffc7e3d5, false), 11);
        add(hero, text(size(available), 34, Color.WHITE, true), 2);
        float fraction = total == 0 ? 0 : available / (float) total;
        add(hero, new Art.Bar(this, fraction, 0x39ffffff, 0xffc4f59d), MATCH, dp(5), 0, 12);
        LinearLayout foot = box(true);
        String mode = live() ? "Android 系统卷" : target == 0 ? "Linux 6.18  ·  免 Root" : "内核直接挂载";
        flex(foot, text(mode, 12, 0xffd0e8dc, false));
        fit(foot, text("总计 " + size(total), 12, 0xffd0e8dc, false));
        add(hero, foot, 10);
        if (!live() && total < (4L << 30)) {
            fit(foot, icon(Art.ARROW, 0xffe1f5df, 15));
            hero.setOnClickListener(v -> {
                if (!busy) expandDialog();
            });
            hero.setFocusable(true);
        }
        add(body, hero, 0);
        LinearLayout actions = box(true);
        add(body, actions, 12);
        if (!live()) {
            flex(actions, button("导入文件", Art.IN, false, this::pickFile));
            gap(actions, 10);
        }
        flex(actions, button("创建快照", Art.ADD, true, this::createSnapshot));
        LinearLayout comp = panel(12);
        pad(comp, 17, 13);
        LinearLayout title = rowTitle(comp, "透明压缩", Art.ZIP);
        if (live())
            fit(title, badge("目录属性"));
        else
            fit(title, badge(files().length() + " 个文件"));
        LinearLayout segment = box(true);
        pad(segment, 4, 4);
        segment.setBackground(curve(paper, 13));
        String current = state.optString("policy");
        for (int i = 0; i < METHODS.length; i++) {
            boolean on = METHODS[i].equals(current);
            final String code = METHODS[i];
            TextView t = text(TITLES[i], 13, on ? accentText : muted, true);
            t.setGravity(Gravity.CENTER);
            t.setMinHeight(dp(36));
            t.setSelected(on);
            click(t, on ? accent : Color.TRANSPARENT, 10, () -> {
                if (!current.equals(code)) setPolicy(code);
            });
            flex(segment, t);
        }
        add(comp, segment, 11);
        String summary = live() ? "仅改变根目录的新建文件策略。已有目录及全局挂载选项仍可能影响结果。"
                                : ("none".equals(current) ? "未指定压缩算法，使用卷默认设置。"
                                                            : "只影响新建文件，已有文件保持原样。");
        add(comp, text(summary, 12, muted, false), 9);
        if (!live()) {
            long logical = state.optLong("bytes"), stored = state.optLong("stored");
            if (logical > 0) {
                rule(comp, 10);
                LinearLayout r = box(true);
                flex(r, text("文件数据", 13, muted, false));
                String detail = stored <= logical
                        ? String.format(Locale.ROOT, "节省 %.1f%%", 100d * (logical - stored) / logical)
                        : "含块对齐开销";
                fit(r, text(detail, 13, stored <= logical ? accent : muted, true));
                add(comp, r, 10);
                add(comp, text(size(logical) + "  →  " + size(stored), 21, ink, true), 4);
                add(comp, text("逻辑大小 → 引用区段，不含元数据和快照", 11, muted, false), 5);
                optimizationControls(comp);
            } else {
                TextView sample = link("写入 4 MiB 文本，测试压缩", this::sample);
                sample.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                sample.setPadding(0, dp(8), 0, dp(2));
                add(comp, sample, 3);
            }
        }
        LinearLayout section = box(true);
        flex(section, text("最近快照", 17, ink, true));
        fit(section, link("查看全部  " + snaps().length(), () -> select(2)));
        add(body, section, 7);
        if (snaps().length() == 0) {
            LinearLayout empty = panel(2);
            rowTitle(empty, "还没有快照", Art.SNAP);
            add(empty,
                    text(live() ? snapshotScope() : "导入文件后创建快照，就能在这里找回旧版本。", 13, muted,
                            false),
                    7);
        } else {
            LinearLayout p = panel(1);
            pad(p, 17, 6);
            for (int i = 0; i < Math.min(2, snaps().length()); i++) snapshotRow(p, i);
        }
    }
    private void optimizationControls(LinearLayout area) {
        JSONObject result = state.optJSONObject("optimization");
        JSONObject plan = state.optJSONObject("optimizationPlan");
        if (result != null) {
            rule(area, 12);
            int changed = result.optInt("changed");
            add(area, text(changed > 0 ? "已优化 " + changed + " 个文件" : "已保留所有原文件",
                    15, accent, true), 12);
            if (changed > 0) {
                add(area, text("本次引用区段减少 " + size(result.optLong("reducedReferences"))
                        + "。原数据仍由压缩前快照保留。", 12, muted, false), 5);
                LinearLayout actions = box(true);
                flex(actions, link("查看明细", () -> optimizationDetails(result)));
                flex(actions, link("对比压缩前后",
                        () -> compareSnapshot(snapshotByName(result.optString("backup")))));
                add(area, actions, 4);
            } else {
                add(area, text("试写后没有更小的文件。当前卷未切换。", 12, muted, false), 5);
            }
        } else if (plan != null && plan.optInt("eligible") > 0) {
            add(area, button("批量优化压缩  ·  " + plan.optInt("eligible") + " 个候选",
                    Art.ZIP, false, () -> startOptimization(plan)), 13);
        }
    }
    private void optimizationDetails(JSONObject result) {
        StringBuilder text = new StringBuilder();
        text.append("已检查 ").append(result.optInt("attempted")).append(" 个候选文件，")
                .append("共 ").append(result.optInt("unchanged")).append(" 个文件沿用原区段。");
        JSONArray changes = result.optJSONArray("changes");
        for (int i = 0; i < changes.length(); i++) {
            JSONObject entry = changes.optJSONObject(i);
            text.append("\n\n").append(entry.optString("name")).append("\n")
                    .append(size(entry.optLong("before"))).append(" → ")
                    .append(size(entry.optLong("after")));
        }
        text.append("\n\n以上是文件引用的区段大小。共享区段可能重复计数，不代表手机实际释放的空间。");
        new AlertDialog.Builder(this).setTitle("压缩明细").setMessage(text.toString())
                .setPositiveButton("知道了", null).show();
    }
    private void startOptimization(JSONObject plan) {
        if (live() || history() || plan.optInt("eligible") == 0) return;
        String policy = state.optString("policy");
        String id = state.optString("uuid");
        String generation = state.optString("generation");
        if (snaps().length() >= 128) {
            message("需要一个快照名额，请先检查旧快照");
            return;
        }
        if (state.optLong("available") < plan.optLong("largest") + (24L << 20)) {
            message("暂存最大文件的空间不足，请先扩容或清理文件");
            return;
        }
        String note = "在可写克隆里用 " + pretty(policy) + " 试写 " + plan.optInt("eligible")
                + " 个文件，共 " + size(plan.optLong("logical")) + "。只用逐字节校验一致、引用区段更少的版本替换原文件。"
                + "\n\n有改动时会保留一份整卷快照。新旧区段会同时占用空间，操作期间请保持应用在前台。";
        confirm("批量优化压缩", note, "开始优化", false,
                () -> commit("正在试写并校验文件", null, 0, "optimize", id, generation, policy));
    }

    private void compareSnapshot(JSONObject snap) {
        if (live() || snap == null) return;
        int t = target;
        String name = snap.optString("name"), uuid = snap.optString("uuid");
        operate("正在逐字节对比", t, 1, () -> storage.doOp(t, "compare", name, uuid), null);
    }

    private JSONObject snapshotByName(String key) {
        for (int i = 0; i < snaps().length(); i++) {
            JSONObject s = snaps().optJSONObject(i);
            if (key.equals(s.optString("name"))) return s;
        }
        return null;
    }
    private String versionTitle(JSONObject snap) {
        if (snap == null) return "当前卷";
        if (snap.optString("label").trim().isEmpty()) return snapTitle(snap);
        return snapTitle(snap) + "  #" + snap.optLong("subvol");
    }
    private void compareVersions(JSONObject left, JSONObject right) {
        if (live() || left == null) return;
        if (right == null) {
            compareSnapshot(left);
            return;
        }
        commit("正在逐字节对比", null, 1, "compare-pair", left.optString("name"),
                left.optString("uuid"), right.optString("name"), right.optString("uuid"));
    }
    private void chooseVersion(boolean first, String original, String targetName) {
        ArrayList<String> labels = new ArrayList<>();
        ArrayList<JSONObject> versions = new ArrayList<>();
        String current = first ? original : targetName;
        String other = first ? targetName : original;
        if (!first) {
            labels.add("当前卷");
            versions.add(null);
        }
        int selected = 0;
        for (int i = 0; i < snaps().length(); i++) {
            JSONObject snap = snaps().optJSONObject(i);
            if (other.equals(snap.optString("name"))) continue;
            if (current.equals(snap.optString("name"))) selected = labels.size();
            labels.add(versionTitle(snap));
            versions.add(snap);
        }
        if (versions.size() <= 1) {
            message("没有其他可比较的版本");
            return;
        }
        new AlertDialog.Builder(this)
                .setTitle(first ? "选择起始快照" : "选择对比版本")
                .setSingleChoiceItems(labels.toArray(new String[0]), selected, (dialog, index) -> {
                    dialog.dismiss();
                    JSONObject item = versions.get(index);
                    if (first) compareVersions(item, snapshotByName(targetName));
                    else compareVersions(snapshotByName(original), item);
                })
                .setNegativeButton("取消", null)
                .show();
    }
    private void comparisonSelector(JSONObject comparison) {
        String start = view, end = comparison.optString("target", CURRENT);
        JSONObject left = snapshotByName(start), right = snapshotByName(end);
        LinearLayout row = box(true);
        TextView a = button(versionTitle(left), -1, false, () -> chooseVersion(true, start, end));
        TextView b = button(versionTitle(right), -1, false, () -> chooseVersion(false, start, end));
        for (TextView t : new TextView[]{a, b}) {
            t.setMaxLines(2);
            t.setEllipsize(TextUtils.TruncateAt.END);
        }
        a.setContentDescription("选择起始快照 " + versionTitle(left));
        b.setContentDescription("选择对比版本 " + versionTitle(right));
        flex(row, a);
        if (right != null) {
            fit(row, iconButton(Art.SWAP, "交换两个快照", () -> compareVersions(right, left)));
        } else {
            TextView arrow = centered("→", 18, muted, false);
            add(row, arrow, dp(38), WRAP, 0, 0);
        }
        flex(row, b);
        add(body, row, 12);
    }
    private String changeTitle(String kind) {
        switch (kind) {
            case "added":
                return "新增";
            case "removed":
                return "已删除";
            case "modified":
                return "内容变化";
            case "storage":
                return "仅存储变化";
            default:
                return "未知";
        }
    }
    private String storedSummary(JSONObject entry) {
        return entry == null ? "无此文件"
                             : size(entry.optLong("bytes")) + "  ·  " + method(entry) + "  ·  引用 "
                        + size(entry.optLong("stored"));
    }
    private void changeDetail(JSONObject row) {
        String name = row.optString("name"), kind = row.optString("kind");
        JSONObject old = row.optJSONObject("before"), now = row.optJSONObject("current");
        String destination = state.optJSONObject("comparison").optString("target", CURRENT);
        String caption = changeTitle(kind);
        if ("storage".equals(kind)) caption += "，文件内容完全相同";
        AlertDialog.Builder dialog = new AlertDialog.Builder(this)
                                             .setTitle(name)
                                             .setMessage(caption + "\n\n" + versionTitle(snapshotByName(view)) + "\n" + storedSummary(old)
                                                     + "\n\n" + versionTitle(snapshotByName(destination)) + "\n" + storedSummary(now))
                                             .setNegativeButton("关闭", null);
        if (old != null)
            dialog.setPositiveButton(CURRENT.equals(destination) ? "恢复快照文件" : "恢复左侧文件",
                    (d, w) -> recoverSingle(name));
        if (!CURRENT.equals(destination) && now != null)
            dialog.setNeutralButton("恢复右侧文件", (d, w) -> recoverFrom(name, destination));
        dialog.show();
    }

    private void comparisonPage(JSONObject comparison) {
        LinearLayout r = box(true);
        fit(r, iconButton(Art.BACK, "返回快照", () -> select(2)));
        fit(r, badge("只读对比"));
        add(r, new View(this), 0, 1, 1, 0);
        fit(r, link("浏览左侧快照", () -> load(1, view)));
        add(body, r, 0);
        heading("快照对比", "点按版本可切换。新增和删除均从左向右计算。");
        comparisonSelector(comparison);
        JSONObject counts = comparison.optJSONObject("counts");
        JSONArray changes = comparison.optJSONArray("changes");
        LinearLayout summary = panel(16);
        LinearLayout metrics = box(true);
        for (String kind : new String[] {"added", "modified", "removed", "storage"}) {
            LinearLayout metric = box(false);
            metric.setGravity(Gravity.CENTER_HORIZONTAL);
            int count = counts.optInt(kind);
            add(metric, centered(String.valueOf(count), 23, count == 0 ? muted : accent, true), 0);
            add(metric, centered(changeTitle(kind), 11, muted, false), 4);
            flex(metrics, metric);
        }
        add(summary, metrics, 0);
        rule(summary, 16);
        pair(summary, "新文件压缩",
                pretty(comparison.optString("beforePolicy")) + "  →  "
                        + pretty(comparison.optString("currentPolicy")),
                ink);
        pair(summary, "逻辑大小",
                size(comparison.optLong("beforeBytes")) + "  →  "
                        + size(comparison.optLong("currentBytes")),
                ink);
        pair(summary, "引用区段",
                size(comparison.optLong("beforeStored")) + "  →  "
                        + size(comparison.optLong("currentStored")),
                ink);
        add(body,
                text(changes.length() + " 项变化   ·   " + counts.optInt("same") + " 项未变", 15, ink,
                        true),
                19);
        if (changes.length() > 0) {
            LinearLayout list = panel(10);
            pad(list, 16, 9);
            for (int i = 0; i < changes.length(); i++) {
                if (i > 0) rule(list, 2);
                JSONObject item = changes.optJSONObject(i);
                String kind = item.optString("kind");
                LinearLayout line = box(true);
                pad(line, 0, 12);
                LinearLayout detail = box(false);
                TextView title = text(item.optString("name"), 15, ink, true);
                title.setMaxLines(2);
                title.setEllipsize(TextUtils.TruncateAt.MIDDLE);
                add(detail, title, 0);
                JSONObject old = item.optJSONObject("before"), now = item.optJSONObject("current");
                String field = "storage".equals(kind) ? "stored" : "bytes";
                String oldCount = old == null ? "—" : size(old.optLong(field));
                String newCount = now == null ? "—" : size(now.optLong(field));
                String sizes = ("storage".equals(kind) ? "引用  " : "") + oldCount + "  →  " + newCount;
                add(detail, text(sizes, 12, muted, false), 6);
                flex(line, detail);
                gap(line, 6);
                fit(line, badge(changeTitle(kind)));
                gap(line, 4);
                fit(line, icon(Art.ARROW, muted, 16));
                click(line, Color.TRANSPARENT, 10, () -> changeDetail(item));
                add(list, line, 0);
            }
        } else {
            add(body, text("两边的文件内容与区段统计一致。", 14, muted, false), 10);
        }
        add(body,
                text("按名称配对文件，比较内容和区段统计。改名会显示为一项删除和一项新增。共享区段可能重复"
                     + "计算。",
                        12, muted, false),
                14);
    }
    private TextView centered(String label, float sp, int color, boolean bold) {
        TextView t = text(label, sp, color, bold);
        t.setGravity(Gravity.CENTER);
        return t;
    }

    private void filesPage() {
        if (!live() && history() && state.optJSONObject("comparison") != null) {
            comparisonPage(state.optJSONObject("comparison"));
            return;
        }
        if (live()) {
            heading("系统文件", "为保护其他应用的数据，系统卷仅提供快照和目录压缩管理。");
            add(body, button("选择其他卷", Art.STACK, false, () -> select(3)), 20);
            return;
        }
        if (history()) {
            LinearLayout r = box(true);
            fit(r, iconButton(Art.BACK, "返回快照", () -> select(2)));
            fit(r, badge("只读快照"));
            add(body, r, 0);
            heading(viewName(), "可导出此版本中的文件，当前文件不会被改动。");
        } else {
            heading("文件",
                    Storage.NAME[target] + "   ·   " + files().length() + " 个文件   ·   "
                            + size(state.optLong("bytes")));
            LinearLayout r = box(true);
            add(body, r, 16);
            flex(r, button("导入文件", Art.IN, true, this::pickFile));
            gap(r, 10);
            flex(r, button("写入样本", Art.ADD, false, this::sample));
        }
        LinearLayout list = panel(16);
        if (files().length() == 0) {
            rowTitle(list, "这里还没有文件", Art.FILE);
            add(list,
                    text(history() ? "这份快照创建时卷中没有文件。"
                                   : "通过系统文件选择器复制文件。原件保留在原位置，单个文件不超过 96 "
                                            + "MiB。",
                            14, muted, false),
                    9);
            return;
        }
        for (int i = 0; i < files().length(); i++) {
            final JSONObject f = files().optJSONObject(i);
            if (i > 0) rule(list, 3);
            LinearLayout row = box(true);
            pad(row, 0, 10);
            ImageView ic = icon(Art.FILE, accent, 20);
            ic.setBackground(curve(tint, 11));
            add(row, ic, dp(38), dp(38), 0, 0);
            gap(row, 11);
            LinearLayout detail = box(false);
            TextView title = text(f.optString("name"), 15, ink, true);
            title.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            title.setMaxLines(2);
            add(detail, title, 0);
            long n = f.optLong("bytes"), stored = f.optLong("stored");
            String status = size(n) + "  ·  "
                    + (f.optLong("encoded") > 0 ? method(f) + "  " + size(stored) : "未压缩");
            add(detail, text(status, 12, muted, false), 5);
            flex(row, detail);
            fit(row, icon(Art.ARROW, muted, 17));
            click(row, Color.TRANSPARENT, 10, () -> fileActions(f));
            add(list, row, i == 0 ? 0 : 3);
        }
        add(body, text("点按文件，可查看区段信息或导出到所选位置。", 12, muted, false), 13);
    }
    private String method(JSONObject f) {
        int m = f.optInt("methods");
        if (f.optLong("encoded") == 0) return "未压缩";
        if (Integer.bitCount(m & 14) > 1) return "混合";
        if ((m & 8) != 0) return "Zstd";
        if ((m & 4) != 0) return "LZO";
        if ((m & 2) != 0) return "Zlib";
        return "混合";
    }
    private void snapshotRow(LinearLayout b, int index) {
        if (index > 0) rule(b, 5);
        JSONObject s = snaps().optJSONObject(index);
        LinearLayout row = box(true);
        pad(row, 0, 8);
        boolean kept = s.optBoolean("kept");
        ImageView ic = icon(kept ? Art.KEEP : Art.LOCK, kept ? accentText : accent, 18);
        ic.setContentDescription(kept ? "已保留" : "只读");
        ic.setBackground(curve(kept ? accent : tint, 17));
        add(row, ic, dp(34), dp(34), 0, 0);
        gap(row, 11);
        LinearLayout detail = box(false);
        add(detail, line(snapTitle(s), 15, ink, true), 0);
        add(detail, text(date(s.optLong("time")) + "   ·   #" + s.optLong("subvol"), 12, muted, false), 6);
        flex(row, detail);
        if (!live()) {
            TextView compare = link("对比", () -> compareSnapshot(s));
            compare.setContentDescription("对比快照 " + snapTitle(s));
            fit(row, compare);
        }
        fit(row, icon(Art.ARROW, muted, 18));
        click(row, Color.TRANSPARENT, 9, () -> snapshotActions(s));
        add(b, row, index == 0 ? 0 : 5);
    }
    private void snapshotsPage() {
        heading("快照", Storage.NAME[target] + "   ·   " + snaps().length() + " / 128 份只读快照");
        LinearLayout actions = box(true);
        flex(actions, button("创建快照", Art.ADD, true, this::createSnapshot));
        if (!live() && snaps().length() > 1) {
            gap(actions, 9);
            flex(actions, button("对比两份", Art.SWAP, false,
                    () -> compareVersions(snaps().optJSONObject(1), snaps().optJSONObject(0))));
        }
        add(body, actions, 16);
        if (!live() && state.has("sentBytes")) {
            String type = state.optBoolean("sentIncremental") ? "增量流" : "完整流";
            add(body, text("已导出 " + type + "  ·  " + state.optString("sentProtocol")
                    + "  ·  " + size(state.optLong("sentBytes")), 14, accent, true), 15);
        }
        if (snaps().length() > 0) {
            LinearLayout list = panel(14);
            int count = 0;
            for (int i = 0; i < snaps().length(); i++) {
                if (snaps().optJSONObject(i).optBoolean("kept")) count++;
                snapshotRow(list, i);
            }
            add(body, text("已保留 " + count + " 份。点按快照可标记保留，防止在本应用中误删。",
                    12, muted, false), 13);
        } else {
            LinearLayout b = panel(14);
            rowTitle(b, "保存此刻的卷状态", Art.SNAP);
            add(b,
                    text("快照只记录创建时的状态。之后修改或删除文件，仍可从快照读取旧内容。", 14, muted,
                            false),
                    9);
        }
        add(body,
                text(live() ? "只保存活动子卷的文件系统状态。嵌套子卷、其他分区和运行中数据库的一致性需要单"
                                        + "独处理。系统卷不提供在线回滚。"
                            : "快照与当前卷共享存储空间。删除快照不一定立即释放空间，重要数据请单独备份。",
                        13, muted, false),
                15);
    }
    private String snapshotScope() {
        JSONObject h = state == null ? null : state.optJSONObject("health");
        if (h == null || h.isNull("nestedSubvolumes")) return "未能核实嵌套子卷，快照可能不完整。";
        long children = h.optLong("nestedSubvolumes");
        return children == 0 ? "未发现直接嵌套的子卷。"
                             : "检测到 " + children + " 个直接嵌套的子卷，其内容不会进入快照。";
    }
    private void startScrub() {
        if (live()) return;
        confirm("校验" + Storage.NAME[target],
                "Scrub "
                + "会读取单设备镜像内的数据和元数据，不请求修复。卷越大耗时越长，请保持应用在前台。校验期间"
                + "仍可能有正常的文件系统写入。",
                "开始校验", false, () -> commit("正在校验卷内数据和元数据", null, 3, "scrub"));
    }
    private void healthPanel() {
        if (state == null) return;
        LinearLayout volume = panel(12);
        rowTitle(volume, "Btrfs 卷状态", Art.STACK);
        pair(volume, "当前卷", Storage.NAME[target], ink);
        JSONObject h = state.optJSONObject("health");
        if (h != null) {
            pair(volume, "扇区 / 节点", size(h.optLong("sectorSize")) + " / " + size(h.optLong("nodeSize")),
                    ink);
            if (!h.isNull("nestedSubvolumes"))
                pair(volume, "直接嵌套子卷", String.valueOf(h.optLong("nestedSubvolumes")),
                        h.optLong("nestedSubvolumes") == 0 ? ink : alert);
            JSONObject errors = h.optJSONObject("deviceErrors");
            if (errors != null) {
                long rw = errors.optLong("read") + errors.optLong("write") + errors.optLong("flush");
                long cs = errors.optLong("corruption") + errors.optLong("generation");
                pair(volume, "读 / 写 / 刷盘错误",
                        errors.optLong("read") + " / " + errors.optLong("write") + " / "
                                + errors.optLong("flush"),
                        rw == 0 ? ink : alert);
                pair(volume, "损坏 / 代数错误",
                        errors.optLong("corruption") + " / " + errors.optLong("generation"),
                        cs == 0 ? ink : alert);
                add(volume, text("设备累计计数。零错误不能保证数据完整。", 12, muted, false), 10);
            } else {
                add(volume,
                        text(h.optLong("devices") > 1 ? "多设备卷未汇总错误计数。"
                                                      : "当前内核没有返回设备错误计数。",
                                13, muted, false),
                        12);
            }
        } else {
            add(volume, text("暂时无法读取卷的设备统计。", 13, muted, false), 10);
        }
        if (live()) {
            add(volume, text(snapshotScope() + "系统卷不提供在线全盘校验或回滚。", 13, muted, false), 11);
            return;
        }
        JSONObject report = state.optJSONObject("scrub");
        if (report != null) {
            rule(volume, 13);
            boolean ok = report.optBoolean("clean");
            add(volume,
                    text(ok ? "本次校验未发现异常" : "有异常或未校验的区段", 15, ok ? accent : alert, true),
                    14);
            pair(volume, "已校验数据", size(report.optLong("dataBytes")), ink);
            pair(volume, "已校验元数据", size(report.optLong("treeBytes")), ink);
            if (!ok) {
                String[] keys = {"readErrors", "checksumErrors", "verifyErrors", "noChecksum",
                        "discardedChecksums", "superErrors", "allocationErrors", "uncorrectable",
                        "corrected", "unverified"};
                String[] labels = {"读取错误", "校验和错误", "元数据校验错误", "缺少校验和",
                        "无对应数据的校验和", "超级块错误", "内存分配错误", "无法修复", "已修复",
                        "未确认的读错误"};
                for (int i = 0; i < keys.length; i++) {
                    long value = report.optLong(keys[i]);
                    if (value != 0) pair(volume, labels[i], String.valueOf(value), alert);
                }
            }
            add(volume, text("仅检查当前 Btrfs 卷，不检查 Android 系统卷。未请求修复。", 12, muted, false), 10);
        }
        add(volume, button("校验卷 · Scrub", Art.CHECK, false, this::startScrub), 14);
    }

    private void devicePage() {
        heading("设备与存储卷",
                Build.MANUFACTURER + "  " + Build.MODEL + "   ·   Android " + Build.VERSION.RELEASE);
        int measured=measuredPoolGiB();
        if (measured>0){
            LinearLayout bound = panel(16);
            rowTitle(bound,"闪存 Btrfs 卷 · "+measured+" GiB",Art.STACK);
            add(bound,text("物理 userdata 的独立范围。Android 系统继续使用加密 F2FS。",13,muted,false),8);
            add(bound,button(target==Storage.POOL && state!=null?"查看 Btrfs 卷":"连接 Btrfs 卷",Art.STACK,true,()->switchVolume(Storage.POOL)),12);
            add(bound,button("调整容量与核验启动",Art.DEVICE,false,()->startActivity(new Intent(this,CapacityActivity.class))),8);
            add(bound,text("本卷没有 Android 文件级加密。不要直接刷回旧内核或更新系统。",12,alert,false),9);
        }
        LinearLayout env = panel(16);
        rowTitle(env, "设备环境", Art.DEVICE);
        String fs = device == null ? "unknown" : device.optString("fs", "unknown");
        boolean verified = state != null && (target == Storage.KERNEL || target == Storage.SYSTEM || target == Storage.POOL);
        boolean known = verified || (device != null && !device.isNull("btrfs")),
                has = verified || (known && device.optBoolean("btrfs"));
        pair(env, "内核版本", System.getProperty("os.version", "—"), ink);
        pair(env, "系统 /data", fs.equals("unknown") ? "不可读取" : fs.toUpperCase(Locale.ROOT), ink);
        pair(env, "Btrfs 驱动", known ? (has ? "已加载" : "未加载") : "当前权限不可见",
                has ? accent : muted);
        pair(env, "内存页大小", size(Os.sysconf(OsConstants._SC_PAGESIZE)), ink);
        try {
            android.app.admin.DevicePolicyManager mgr =
                    (android.app.admin.DevicePolicyManager) getSystemService(DEVICE_POLICY_SERVICE);
            int e = mgr.getStorageEncryptionStatus();
            String name = e == 5 ? "文件级加密" : (e == 3 || e == 4) ? "已加密" : "未确认";
            pair(env, "存储加密", name, ink);
        } catch (Exception ignored) {
        }
        if (state != null && !live() && target!=Storage.POOL) {
            rule(env, 15);
            LinearLayout current = box(true);
            flex(current,
                    text(Storage.NAME[target] + "  ·  " + size(state.optLong("total")), 13, ink, true));
            if (state.optLong("total") < (4L << 30))
                fit(current, link("扩容", this::expandDialog));
            else
                fit(current, badge("已达上限"));
            add(env, current, 7);
            if (target == Storage.KERNEL) pair(env, "内核卷连接", "已验证", accent);
        }
        if (measured == 0) {
            LinearLayout plan = panel(14);
            rowTitle(plan, "双卷容量规划", Art.DEVICE);
            add(plan, text("预览 Android F2FS 与独立 Btrfs 的容量分配。仅保存草案，不改分区。", 13, muted, false), 9);
            add(plan, button("容量规划", Art.DEVICE, false,
                    () -> startActivity(new Intent(this, CapacityActivity.class))), 10);
        }
        healthPanel();
        add(body, text("选择存储卷", 17, ink, true), 20);
        volumeCard(0, "无需 Root。使用内置 Linux 6.18 处理私有镜像，清除应用数据会删除此卷。", true);
        volumeCard(1, "使用设备内核和独立镜像，需要 Root。卸载应用后此卷仍保留。", !known || has);
        volumeCard(2,
                fs.equals("btrfs") ? "仅连接已部署的 @userdata 和管理挂载点，需要 Root。不能在线回滚。"
                                   : "需要预先部署 Btrfs /data。应用不会格式化或改动当前系统分区。",
                fs.equals("btrfs"));
        LinearLayout foot = box(true);
        fit(foot, link("开源代码", () -> openSite("https://github.com/csbxd/Canopy-Btrfs")));
        gap(foot, 10);
        fit(foot, link("许可与说明", this::help));
        add(body, foot, 12);
    }
    private void expandDialog() {
        if (live() || state == null) return;
        ArrayList<String> labels = new ArrayList<>();
        ArrayList<Integer> sizes = new ArrayList<>();
        for (int mib : new int[] {1024, 2048, 4096}) {
            if (state.optLong("total") < ((long) mib << 20)) {
                labels.add(size((long) mib << 20));
                sizes.add(mib);
            }
        }
        if (sizes.isEmpty()) return;
        new AlertDialog.Builder(this)
                .setTitle("扩容 · " + Storage.NAME[target])
                .setItems(labels.toArray(new String[0]),
                        (d, i) -> {
                            String desc = "将稀疏镜像从 " + size(state.optLong("total")) + " 扩展到 "
                                    + labels.get(i)
                                    + "，实际占用随数据增长。扩容不提供缩小操作，请先导出重要文件。";
                            confirm("确认扩容", desc, "扩容", false,
                                    ()
                                            -> commit("正在扩容", "卷容量已更新", 0, "grow",
                                                    sizes.get(i).toString()));
                        })
                .setNegativeButton("取消", null)
                .show();
    }
    private void volumeCard(int id, String desc, boolean enabled) {
        LinearLayout b = panel(10);
        LinearLayout r = rowTitle(b, Storage.NAME[id],
                id == 0 ? Art.FILE
                        : id == 1 ? Art.STACK
                                  : Art.DEVICE);
        if (id == target && state != null)
            fit(r, badge("使用中"));
        else if (!enabled)
            fit(r, text("不可用", 12, muted, true));
        else
            fit(r, icon(Art.ARROW, accent, 19));
        add(b, text(desc, 13, muted, false), 8);
        if (enabled) click(b, card, 20, () -> switchVolume(id));
    }
    private void openSite(String url) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        } catch (ActivityNotFoundException e) {
            info(url);
        }
    }
    private void message(String s) {
        Toast.makeText(this, s, Toast.LENGTH_SHORT).show();
    }
    private void select(int index) {
        if (busy) return;
        if(state==null && target==Storage.POOL && index!=3){
            switchVolume(Storage.POOL);return;
        }
        if (history()) {
            load(index, CURRENT);
            return;
        }
        tab = index;
        error = null;
        drawPage();
    }
    private void refresh() {
        if(state==null && target==Storage.POOL) {switchVolume(Storage.POOL);return;}
        int t = target;
        String v = error != null && history() ? CURRENT : view;
        if (error == null && history() && state != null && state.optJSONObject("comparison") != null) {
            JSONObject comparison = state.optJSONObject("comparison");
            String key = comparison.optString("target", CURRENT);
            compareVersions(snapshotByName(v), snapshotByName(key));
            return;
        }
        operate("正在读取卷状态", t, tab, () -> {
            device = storage.probe();
            return state == null && t == 0 ? storage.doOp(t, "init") : storage.doOp(t, "status", v);
        }, "已刷新");
    }
    private void load(int index, String which) {
        int t = target;
        operate("正在读取文件", t, index, () -> storage.doOp(t, "status", which), null);
    }
    private void operate(String label, int to, int next, Callable<JSONObject> job, String done) {
        if (busy || closed) return;
        busy = true;
        error = null;
        notice.setText(label + "…");
        notice.setVisibility(View.VISIBLE);
        io.execute(() -> {
            try {
                final JSONObject fresh = job.call();
                if (fresh == null || !fresh.optString("fs").equals("btrfs")
                        || fresh.optJSONArray("files") == null || fresh.optJSONArray("snapshots") == null)
                    throw new IOException("卷状态无效。");
                ui.post(() -> {
                    if (closed) return;
                    busy = false;
                    state = fresh;
                    target = to;
                    tab = next;
                    view = fresh.optString("view", CURRENT);
                    drawPage();
                    if (done != null) message(done);
                    if (deferredUri != null) {
                        Uri uri = deferredUri;
                        deferredUri = null;
                        handleDocument(deferredPicker, uri);
                    }
                });
            } catch (Exception ex) {
                String detail = ex.getMessage();
                if (detail == null) detail = ex.getClass().getSimpleName();
                if (detail.contains("Cannot run program \"su\"")) detail = "未找到可用的 Root 授权工具。";
                final String failure = detail;
                ui.post(() -> {
                    if (closed) return;
                    busy = false;
                    error = failure;
                    // Keep the previous view until a new operation succeeds.
                    drawPage();
                });
            }
        });
    }
    private void commit(String action, String done, int next, String... cmd) {
        int t = target;
        operate(action, t, next, () -> storage.doOp(t, cmd), done);
    }
    private void confirm(String title, String desc, String yes, boolean destructive, Runnable action) {
        AlertDialog d = new AlertDialog.Builder(this)
                                .setTitle(title)
                                .setMessage(desc)
                                .setNegativeButton("取消", null)
                                .setPositiveButton(yes, (v, w) -> action.run())
                                .show();
        if (destructive) d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(alert);
    }
    private void switchVolume(int to) {
        if (to == target && state != null) {
            select(0);
            return;
        }
        Runnable enter = ()
                -> operate("正在检查 " + Storage.NAME[to], to, 0,
                        ()
                                -> storage.doOp(to, to == Storage.SYSTEM ? "status" : "init"),
                        "已切换至" + Storage.NAME[to]);
        if (to == Storage.PRIVATE) {
            enter.run();
            return;
        }
        String desc = to == Storage.POOL
                ? "将通过已授权的 Root 控制器确认本次启动、硬件边界与卷身份，再挂载独立 Btrfs 卷。仅处理此卷，不自动导入手机文件。"
                : to == Storage.KERNEL
                ? "将请求 Root 授权，打开现有的独立镜像，首次使用会创建 512 MiB 稀疏镜像。\n\n位置  "
                        + "/data/adb/canopy-btrfs/"
                        + "volume."
                          + "img\n\n每次操作使用隔离挂载。该卷与应用私有卷相互独立，卸载应用后仍会保留。"
                : "只连接已由系统管理员部署的 /mnt/canopy 与 /data。将请求 Root "
                        + "权限，核对文件系统、子卷和目录归属。任何一项不匹配都会停止。";
        confirm("连接" + Storage.NAME[to], desc, "继续", false, enter);
    }
    private void setPolicy(String method) {
        String label = pretty(method);
        String desc = method.equals("none")
                ? "清除目录的显式压缩属性。后续新建文件使用文件系统默认策略。"
                : "对新建文件使用 " + label + "。已有文件不会被重写，内核仍可能跳过压缩收益较低的内容。";
        if (live()) desc += "\n\n变更作用于系统 /data 根目录，请确认已准备好独立备份。";
        confirm("切换到" + (method.equals("none") ? "默认设置" : " " + label), desc, "应用", false,
                () -> commit("正在更新压缩策略", "已应用" + label, 0, "policy", method));
    }
    private void createSnapshot() {
        prompt("创建只读快照", "快照名称（可选）", "", 64, true,
                live() ? snapshotScope() + "不会包含其他挂载点。请单独同步运行中的应用和数据库。"
                       : "保存 " + Storage.NAME[target] + " 的当前状态。重要文件请另行备份。",
                "创建", name -> commit("正在保存快照", "已创建只读快照", 2, "snapshot", name));
    }
    private interface TextAction {
        void accept(String value);
    }
    private void prompt(String title, String hint, String start, int max, boolean optional, String detail,
            String ok, TextAction action) {
        LinearLayout outer = box(false);
        pad(outer, 22, 5);
        EditText edit = new EditText(this);
        edit.setSingleLine(true);
        edit.setHint(hint);
        edit.setText(start);
        edit.setSelectAllOnFocus(!start.isEmpty());
        edit.setTextSize(16);
        add(outer, edit, 6);
        add(outer, text(detail, 13, muted, false), 9);
        AlertDialog d = new AlertDialog.Builder(this)
                                .setTitle(title)
                                .setView(outer)
                                .setPositiveButton(ok, null)
                                .setNegativeButton("取消", null)
                                .show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            String s = edit.getText().toString().trim();
            if (!optional && (s.isEmpty() || s.equals(".") || s.equals("..") || s.contains("/"))) {
                edit.setError("请输入有效的文件名");
                return;
            }
            if (s.getBytes(StandardCharsets.UTF_8).length > max) {
                edit.setError("名称不能超过 " + max + " 个 UTF-8 字节");
                return;
            }
            if (s.matches(".*[\\p{Cntrl}].*")) {
                edit.setError("不能包含控制字符");
                return;
            }
            d.dismiss();
            action.accept(s);
        });
    }
    private void snapshotActions(JSONObject item) {
        String key = item.optString("name"), uuid = item.optString("uuid"), title = snapTitle(item);
        boolean kept = item.optBoolean("kept");
        ArrayList<String> actions = new ArrayList<>();
        if (!live()) {
            actions.add("浏览只读文件");
            actions.add("与当前卷对比");
            if (snaps().length() > 1) actions.add("与另一份快照对比");
            actions.add("导出 Btrfs 流");
            actions.add("恢复到此版本");
        }
        actions.add(kept ? "取消保留" : "标记保留");
        actions.add("快照信息");
        if (!kept) actions.add("删除快照");
        String[] options = actions.toArray(new String[0]);
        new AlertDialog.Builder(this)
                .setTitle(title)
                .setItems(options,
                        (d, i) -> {
                            String op = options[i];
                            if (op.equals("浏览只读文件"))
                                load(1, key);
                            else if (op.equals("与当前卷对比"))
                                compareSnapshot(item);
                            else if (op.equals("与另一份快照对比"))
                                chooseVersion(false, key, CURRENT);
                            else if (op.equals("标记保留") || op.equals("取消保留"))
                                commit("正在更新保留标记", kept ? "已取消保留" : "已标记保留",
                                        tab, "keep", key, uuid, kept ? "off" : "on");
                            else if (op.equals("导出 Btrfs 流"))
                                sendOptions(item);
                            else if (op.equals("恢复到此版本")) {
                                confirm("恢复到「" + title + "」",
                                        "当前卷中的文件及压缩策略会切换到此版本。操作前会自动保留当前状态的"
                                                + "只读快照。",
                                        "恢复", false,
                                        ()
                                                -> commit("正在恢复", "恢复完成，原状态已保存", 1,
                                                        "restore", key, uuid));
                            } else if (op.equals("快照信息")) {
                                new AlertDialog.Builder(this)
                                        .setTitle("快照信息")
                                        .setMessage("名称  " + title + "\n创建  "
                                                + date(item.optLong("time")) + "\n只读  是\n子卷 ID  "
                                                + item.optLong("subvol") + "\n代数  "
                                                + item.optLong("generation") + "\nUUID\n" + uuid)
                                        .setPositiveButton("关闭", null)
                                        .show();
                            } else if (op.equals("删除快照") && !kept) {
                                confirm("删除「" + title + "」",
                                        "这份快照将无法再恢复。不会删除当前文件，共享区段可能继续占用空间"
                                                + "。",
                                        "删除快照", true,
                                        () -> commit("正在删除", "已删除快照", 2, "drop", key, uuid));
                            }
                        })
                .setNegativeButton("取消", null)
                .show();
    }
    private void sample() {
        String sample =
                "压缩样本-" + new SimpleDateFormat("MMdd-HHmmss", Locale.ROOT).format(new Date()) + ".txt";
        commit("正在生成 4 MiB 样本", "已写入测试文本", tab, "sample", sample);
    }
    private void fileActions(JSONObject f) {
        String name = f.optString("name");
        String facts = "逻辑大小   " + size(f.optLong("bytes")) + "\n引用区段   "
                + size(f.optLong("stored")) + "\n已压缩数据   " + size(f.optLong("encoded")) + "\n区段数   "
                + f.optLong("extents") + "\n实际算法   " + method(f) + "\n修改时间   "
                + date(f.optLong("modified") * 1000L);
        AlertDialog.Builder b = new AlertDialog.Builder(this)
                                        .setTitle(name)
                                        .setMessage(facts)
                                        .setPositiveButton("导出文件", (d, w) -> chooseExport(f))
                                        .setNegativeButton("关闭", null);
        if (history()) {
            b.setNeutralButton("恢复文件", (d, w) -> recoverSingle(name));
        } else {
            b.setNeutralButton("更多操作", (d, w) -> fileMenu(f));
        }
        b.show();
    }
    private void recoverSingle(String name) {
        recoverFrom(name, view);
    }
    private void recoverFrom(String name, String id) {
        for (int i = 0; i < snaps().length(); i++) {
            JSONObject item = snaps().optJSONObject(i);
            if (!id.equals(item.optString("name"))) continue;
            String uuid = item.optString("uuid");
            confirm("只恢复这个文件",
                    "从「" + versionTitle(item) + "」将「" + name
                            + "」复制回当前卷。如果已有同名文件，会先创建安全快照。其他文件保持原样。",
                    "恢复", false,
                    () -> commit("正在恢复文件", "已恢复至当前卷", 1, "recover-file", id, uuid, name));
            return;
        }
        message("此快照已不可用，请刷新");
    }
    private void fileMenu(JSONObject file) {
        String name = file.optString("name");
        String[] choices = {"快速复制 · Reflink", "用当前策略重新压缩", "删除文件"};
        new AlertDialog.Builder(this)
                .setTitle(name)
                .setItems(choices,
                        (dialog, i) -> {
                            if (i == 0) {
                                prompt("快速复制", "副本名称", "副本-" + name, 112, false,
                                        "使用 Btrfs 写时复制。两个文件起初共享数据区段，之后可以分别修改。",
                                        "复制",
                                        copy
                                        -> commit("正在复制并校验", "已创建副本", 1, "clone-file", name,
                                                copy));
                            } else if (i == 1) {
                                String policy = pretty(state.optString("policy"));
                                confirm("按" + policy + "策略重写",
                                        "将先创建只读快照，再写入临时文件。只有逐字节校验通过才会替换原件。"
                                                + "实际占用可能增加。",
                                        "重写", false,
                                        ()
                                                -> commit("正在重写并校验", "重写完成，原快照已保留", 1,
                                                        "recompress", name));
                            } else {
                                confirm("删除文件",
                                        "从当前卷删除「" + name + "」。已有快照中的文件仍会保留。", "删除",
                                        true, () -> commit("正在删除", "文件已删除", 1, "remove", name));
                            }
                        })
                .setNegativeButton("取消", null)
                .show();
    }
    private void pickFile() {
        if (live() || history()) return;
        importTarget = target;
        try {
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                                           .addCategory(Intent.CATEGORY_OPENABLE)
                                           .setType("*/*")
                                           .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                                           .putExtra(Intent.EXTRA_LOCAL_ONLY, true),
                    OPEN);
        } catch (ActivityNotFoundException e) {
            message("未找到系统文件选择器");
        }
    }
    private void sendOptions(JSONObject snap) {
        if (live()) return;
        ArrayList<JSONObject> bases = new ArrayList<>();
        ArrayList<String> labels = new ArrayList<>();
        labels.add("完整导出");
        for (int i = 0; i < snaps().length(); i++) {
            JSONObject item = snaps().optJSONObject(i);
            if (item.optLong("subvol") < snap.optLong("subvol")) {
                bases.add(item);
                labels.add("增量  ·  基于 " + versionTitle(item));
            }
        }
        new AlertDialog.Builder(this)
                .setTitle("导出「" + versionTitle(snap) + "」")
                .setItems(labels.toArray(new String[0]),
                        (d, index) -> sendProtocol(snap, index == 0 ? null : bases.get(index - 1)))
                .setNegativeButton("取消", null)
                .show();
    }

    private void sendProtocol(JSONObject snap, JSONObject base) {
        String note = base == null
                ? "完整流包含这份快照中的所有文件。"
                : "只导出相对于「" + versionTitle(base)
                        + "」的变化。接收端需要事先收到并保留同一份只读基线。";
        note += "\n\n使用 Linux 的 btrfs receive 接收。v1 兼容旧内核，v2 可保留压缩区段，需发送内核及接收工具支持。"
                + "导出期间请保持应用在前台。";
        new AlertDialog.Builder(this)
                .setTitle("选择 Btrfs Send 协议")
                .setMessage(note)
                .setPositiveButton("压缩流 v2", (d, w) -> createStream(snap, base, "v2"))
                .setNeutralButton("兼容 v1", (d, w) -> createStream(snap, base, "v1"))
                .setNegativeButton("取消", null)
                .show();
    }

    private void createStream(JSONObject snap, JSONObject base, String protocol) {
        if (live()) return;
        ArrayList<String> parts = new ArrayList<>(Arrays.asList(
                "send", protocol, snap.optString("name"), snap.optString("uuid")));
        String title = "Canopy-" + snap.optLong("subvol");
        if (base != null) {
            parts.add(base.optString("name"));
            parts.add(base.optString("uuid"));
            title += "-from-" + base.optLong("subvol");
        }
        exportTarget = target;
        pendingStream = parts.toArray(new String[0]);
        try {
            startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("application/octet-stream")
                    .putExtra(Intent.EXTRA_TITLE, title + "-" + protocol + ".btrfs")
                    .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION), SEND);
        } catch (ActivityNotFoundException e) {
            pendingStream = null;
            message("未找到系统文件选择器");
        }
    }
    private void chooseExport(JSONObject f) {
        exportTarget = target;
        exportName = f.optString("name");
        exportSize = f.optLong("bytes");
        exportView = view;
        String mime = java.net.URLConnection.guessContentTypeFromName(exportName);
        if (mime == null) mime = "application/octet-stream";
        try {
            startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                                           .addCategory(Intent.CATEGORY_OPENABLE)
                                           .setType(mime)
                                           .putExtra(Intent.EXTRA_TITLE, exportName)
                                           .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION),
                    SAVE);
        } catch (ActivityNotFoundException e) {
            message("未找到系统文件选择器");
        }
    }
    protected void onActivityResult(int request, int result, Intent intent) {
        super.onActivityResult(request, result, intent);
        if (result != RESULT_OK || intent == null || intent.getData() == null) {
            if (request == SEND) pendingStream = null;
            return;
        }
        Uri uri = intent.getData();
        if (!ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            message("请通过系统文件选择器选择文件");
            return;
        }
        if (busy) {
            deferredPicker = request;
            deferredUri = uri;
            return;
        }
        handleDocument(request, uri);
    }
    private void handleDocument(int request, Uri uri) {
        // Android may have reclaimed this activity while DocumentsUI was open.
        // Do not silently send a selected file to a different storage target.
        if ((request == OPEN && importTarget != target) || ((request == SAVE || request == SEND) && exportTarget != target)) {
            message("原卷已关闭，请重新选择存储卷和文件。");
            return;
        }
        if (request == SEND && pendingStream != null && !live()) {
            final String[] command = pendingStream;
            pendingStream = null;
            final int t = target;
            final JSONObject previous = state;
            operate("正在导出 Btrfs 流", t, 2, () -> {
                long sent = storage.sendSnapshot(t, uri, command);
                JSONObject current = previous == null ? storage.doOp(t, "status") : previous;
                current.put("sentBytes", sent);
                current.put("sentProtocol", command[1]);
                current.put("sentIncremental", command.length == 6);
                return current;
            }, "已导出 Btrfs 快照流");
        } else if (request == SAVE && exportName != null) {
            final String name = exportName, v = exportView;
            final int t = exportTarget;
            final long len = exportSize;
            exportName = null;
            operate("正在导出", t, 1, () -> {
                storage.export(t, v, name, len, uri);
                return storage.doOp(t, "status", v);
            }, "已导出到所选位置");
        } else if (request == OPEN && !history() && !live() && state != null) {
            String suggestion = storage.displayName(uri);
            if (suggestion.length() > 200) suggestion = suggestion.substring(0, 200);
            prompt("导入文件", "文件名", suggestion, 112, false,
                    "原文件留在原位置。单个文件上限为 96 MiB。", "导入", name -> {
                        boolean exists = false;
                        for (int i = 0; i < files().length(); i++)
                            exists |= name.equals(files().optJSONObject(i).optString("name"));
                        final int t = target;
                        final boolean replace = exists;
                        Runnable run = ()
                                -> operate("正在导入", t, 1,
                                        () -> storage.put(t, uri, name, replace), "已导入文件");
                        if (exists)
                            confirm("替换同名文件",
                                    "「" + name + "」已存在。继续会替换当前版本，已有快照不受影响。",
                                    "替换", true, run);
                        else
                            run.run();
                    });
        }
    }
}
