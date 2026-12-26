// SPDX-License-Identifier: GPL-2.0-only
//! Drive the unmodified release application through the UI of the disposable
//! SDK guest. This code has no ADB dependency or physical device selector.
use super::*;

pub fn requested() -> bool {
    Path::new("app.enabled").is_file()
}

// The SDK's early virtconsole does not provide a Java launcher for
// uiautomator. Use the framework's native input and activity services.
// The geometry is specific to the verified APK, SDK 36 at 720x1280, 320 dpi.
fn selected(page: &str) -> Option<&'static str> {
    let activity = page.split_once("[MainActivity]")?.1;
    let mut choices = activity
        .lines()
        .filter(|s| s.contains("android.widget.TextView{") && s.contains(" VFED..C.. ..S"));
    let bound = choices
        .next()?
        .split_whitespace()
        .last()?
        .strip_suffix('}')?;
    if choices.next().is_some() {
        return None;
    }
    match bound {
        "8,8-150,80" => Some("Zstd"),
        "150,8-292,80" => Some("LZO"),
        "292,8-434,80" => Some("Zlib"),
        _ => None,
    }
}
const COMPONENT: &str = "io.github.csbxd.canopy/io.github.csbxd.canopy.MainActivity";
fn drawn(focus: &str, windows: &str, dialog: bool) -> bool {
    let mut count = 0;
    for window in windows.split("Window #").skip(1) {
        if window
            .lines()
            .next()
            .is_some_and(|line| line.contains(COMPONENT))
        {
            if !window.contains("mDrawState=HAS_DRAWN")
                || !window.contains("shown=true")
                || !window.contains("isVisible=true")
            {
                return false;
            }
            count += 1;
        }
    }
    focus.contains(COMPONENT) && count == if dialog { 2 } else { 1 }
}
fn check_focus(s: &mut UnixStream, dialog: bool) -> Result<()> {
    // Focus alone may be assigned before the confirmation dialog has rendered
    // under software rendering. Wait for surfaces, never replay an input event.
    for _ in 0..15 {
        let windows = guest(
            s,
            "dumpsys window windows </dev/null 2>&1 | grep -E '^ *Window #[0-9]|mDrawState=|isVisible='",
        )?;
        let focused = guest(
            s,
            "dumpsys window </dev/null 2>&1 | grep mCurrentFocus |head -1",
        )?;
        if drawn(&focused, &windows, dialog) {
            return Ok(());
        }
        sleep(Duration::from_millis(300));
    }
    Err(io::Error::other(format!(
        "expected visible Canopy window, dialog={dialog}"
    )))
}
fn wait_for(s: &mut UnixStream, stage: &str, policy: &str, sample: bool) -> Result<()> {
    let mut screen = String::new();
    for _ in 0..20 {
        screen = guest(
            s,
            "dumpsys activity top </dev/null 2>&1 | sed -n '/\\[MainActivity\\]/,$p' |head -100",
        )?;
        if selected(&screen) == Some(policy)
            && if sample {
                screen.contains(" 34,327-618,384}") && screen.contains(" 34,394-618,426}")
            } else {
                screen.contains(" 34,247-618,327}")
            }
        {
            check_focus(s, false)?;
            return Ok(());
        }
        sleep(Duration::from_millis(450));
    }
    fs::write(format!("{stage}/app-view.txt"), screen)?;
    Err(io::Error::other(format!(
        "expected policy {policy} with sample={sample}"
    )))
}
#[derive(Clone, Copy)]
enum Action {
    Sample,
    Lzo,
    Zlib,
    Apply,
}
fn tap(s: &mut UnixStream, action: Action) -> Result<()> {
    if matches!(action, Action::Apply) {
        sleep(Duration::from_millis(950));
    }
    check_focus(s, matches!(action, Action::Apply))?;
    let (x, y) = match action {
        Action::Sample => (230, 939),
        Action::Lzo => (280, 788),
        Action::Zlib => (425, 788),
        Action::Apply => (580, 742),
    };
    let reply = exchange(s, &format!("cmd input tap {x} {y} </dev/null 2>&1|cat"))?;
    require(reply.is_empty(), &format!("input: {reply}"))?;
    sleep(Duration::from_millis(550));
    Ok(())
}

#[test]
fn focus_alone_cannot_confirm_a_dialog() {
    let one = format!(
        "  Window #6 Window{{abc u0 {COMPONENT}}}:\n   Surface: shown=true   mDrawState=HAS_DRAWN\n isVisible=true\n"
    );
    let two = format!("{one}{one}");
    assert!(drawn(COMPONENT, &one, false));
    assert!(!drawn(COMPONENT, &one, true));
    assert!(drawn(COMPONENT, &two, true));
    assert!(!drawn("Launcher", &two, true));
    for state in ["HAS_DRAWN", "shown=true", "isVisible=true"] {
        assert!(!drawn(COMPONENT, &two.replacen(state, "unknown", 1), true));
    }
}
pub(super) fn private_hash(s: &mut UnixStream) -> Result<String> {
    // No user-specified path, no other application and no ADB device.
    let record = direct::admin(
        s,
        "cd /data/user/0/io.github.csbxd.canopy/no_backup/canopy && stat -c %s volume.img && sha256sum volume.img",
    )?;
    let mut fields = record.split_whitespace();
    require(fields.next() == Some("536870912"), "private volume length")?;
    let value = fields.next().unwrap_or("");
    require(
        value.len() == 64 && value.bytes().all(|v| v.is_ascii_hexdigit()),
        "private volume digest",
    )?;
    Ok(value.to_owned())
}

/// Compare before reopening the app, which may advance its private
/// filesystem's generation even on a status read.
pub fn verify_history(boots: [&Value; 5]) -> Result<()> {
    for (prior, next) in [(0, 1), (1, 2), (0, 3), (2, 4)] {
        let from = &boots[prior]["private_after_sha256"];
        let to = &boots[next]["private_before_sha256"];
        require(
            from.is_string() && from == to,
            "private app data did not follow its Android branch",
        )?;
    }
    require(
        boots[0]["private_after_sha256"] != boots[2]["private_after_sha256"]
            && boots[3]["private_after_sha256"] != boots[2]["private_after_sha256"],
        "restored and original versions must be distinct",
    )
}

#[test]
fn history_rejects_the_wrong_branch() {
    let row = |a, b| json!({"private_before_sha256":a,"private_after_sha256":b});
    let boots = [
        row("", "a"),
        row("a", "b"),
        row("b", "c"),
        row("a", "d"),
        row("c", "e"),
    ];
    assert!(verify_history(boots.each_ref()).is_ok());
    for i in 1..5 {
        let mut changed = boots.clone();
        changed[i]["private_before_sha256"] = json!("other");
        assert!(verify_history(changed.each_ref()).is_err());
    }
}

pub fn exercise(s: &mut UnixStream, stage: &str, layered: bool) -> Result<Value> {
    s.set_read_timeout(Some(Duration::from_secs(35)))?;
    let result = exercise_inner(s, stage, layered);
    if result.is_err()
        && let Ok(log) = exchange(
            s,
            "logcat -d -v brief -t 200 |grep -iE 'canopy|PackageManager|exception|avc: denied|AndroidRuntime'|tail -35",
        )
    {
        let _ = fs::write(format!("{stage}/app-diagnostics.txt"), log);
    }
    s.set_read_timeout(Some(Duration::from_secs(4)))?;
    result
}

fn exercise_inner(s: &mut UnixStream, stage: &str, layered: bool) -> Result<Value> {
    if stage == "first" {
        let length = fs::metadata("seed/Canopy.apk")?.len();
        let source = if layered {
            "/vendor/etc/Canopy.apk"
        } else {
            "/mnt/canopy/Canopy.apk"
        };
        let install = direct::admin(
            s,
            &format!("cat {source} | pm install -S {length} 2>&1 | cat"),
        )?;
        require(
            install.lines().any(|l| l.trim() == "Success"),
            &format!("APK install: {install}"),
        )?;
    }
    let expected = sha(Path::new("seed/Canopy.apk"))?;
    let installed = direct::admin(
        s,
        "sha256sum /data/app/~~*/io.github.csbxd.canopy-*/base.apk",
    )?;
    require(
        installed.split_whitespace().next() == Some(&expected),
        "installed APK digest mismatch",
    )?;
    let initial = if stage == "first" {
        None
    } else {
        Some(private_hash(s)?)
    };
    require(
        guest(s, "wm size </dev/null 2>&1|cat")? == "Physical size: 720x1280",
        "unexpected test display",
    )?;
    let start = exchange(
        s,
        "am start -W -n io.github.csbxd.canopy/.MainActivity </dev/null 2>&1 |cat",
    )?;
    require(
        start.contains("Status: ok"),
        &format!("activity start: {start}"),
    )?;
    let before = match stage {
        "first" | "update" | "trial" | "restored" => "Zstd",
        "prepare" | "retry" | "verify" | "current" | "final" => "LZO",
        _ => return Err(io::Error::other("expected app test sequence")),
    };
    wait_for(s, stage, before, stage != "first")?;
    if stage == "first" {
        tap(s, Action::Sample)?;
        wait_for(s, stage, before, true)?;
    }
    let new = match stage {
        "update" => Some(("LZO", Action::Lzo)),
        "trial" | "restored" => Some(("Zlib", Action::Zlib)),
        _ => None,
    };
    if let Some((policy, choice)) = new {
        tap(s, choice)?;
        tap(s, Action::Apply)?;
        wait_for(s, stage, policy, true)?;
    }
    let owner = guest(
        s,
        "dumpsys activity activities </dev/null 2>&1|grep topResumedActivity |head -1",
    )?;
    require(
        owner.contains("io.github.csbxd.canopy/.MainActivity"),
        "activity not in foreground",
    )?;
    let stop = exchange(
        s,
        "am force-stop io.github.csbxd.canopy </dev/null 2>&1|cat;sync",
    )?;
    require(stop.is_empty(), "failed to quiesce test app")?;
    Ok(
        json!({"apk_sha256":expected,"started":true,"sample_bytes":4194304,
        "private_policy_before":before,"private_policy_after":new.map(|p|p.0).unwrap_or(before),
        "private_before_sha256":initial,"private_after_sha256":private_hash(s)?,
        "package":"io.github.csbxd.canopy","used_root_in_app":false}),
    )
}

#[test]
fn selection_must_come_from_the_expected_view() {
    let page = "[MainActivity]\n android.widget.TextView{abc VFED..C.. ..S..... 8,8-150,80}";
    assert_eq!(selected(page), Some("Zstd"));
    assert_eq!(selected(&page.replace("8,8-150", "150,8-292")), Some("LZO"));
    assert_eq!(selected(&page.replace("MainActivity", "Other")), None);
    assert_eq!(selected(&page.replace("..S", "...")), None);
    assert_eq!(selected(&format!("{page}\n{page}")), None);
}
