// SPDX-License-Identifier: GPL-2.0-only
//! One new Android SQLite database on a disposable product. A live connection
//! holds a second write transaction open while the native snapshot is taken.
use super::*;

const DIR: &str = "/data/local/tmp/canopy-wal";
const CREATE: &str = "CREATE TABLE sample(i INTEGER PRIMARY KEY, gen INTEGER NOT NULL, body TEXT NOT NULL); WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<256) INSERT INTO sample SELECT i,1,printf('%04096d',i+10000) FROM n;";
pub const CYCLES: u32 = 12;

pub fn round(stage: &str) -> Option<u32> {
    if stage == "interrupted" {
        return Some(1);
    }
    let n: u32 = stage.strip_prefix("cut-")?.parse().ok()?;
    ((1..=CYCLES).contains(&n) && stage == format!("cut-{n:02}")).then_some(n)
}
pub fn cycling() -> bool {
    Path::new("repeated.enabled").is_file()
}
fn original_generation() -> u32 {
    if cycling() { CYCLES + 1 } else { 2 }
}

pub fn previous(stage: &str) -> Option<u32> {
    if !interrupt_test() {
        return None;
    }
    if stage == "update" {
        return Some(original_generation());
    }
    round(stage).filter(|n| *n > 1)
}

fn work_for(generation: u32) -> String {
    if generation == 1 {
        DIR.to_owned()
    } else {
        format!("/data/local/tmp/canopy-wal-{generation}")
    }
}
const START: &str = r#"mkdir -m 700 @WORK@ && cd @WORK@ && (
  (
    {
      echo "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=0; PRAGMA cache_size=12; PRAGMA cache_spill=ON;";
      echo "BEGIN IMMEDIATE; @COMMIT@ COMMIT;";
      echo ".output committed";
      echo "PRAGMA journal_mode; PRAGMA synchronous; PRAGMA wal_autocheckpoint; SELECT count(*) FROM sample WHERE gen=@GEN@;";
      echo ".output stdout";
      i=0;
      while [ ! -f advance ] && [ "$i" -lt 300 ]; do i=$((i+1)); sleep 0.2; done;
      echo "BEGIN IMMEDIATE; UPDATE sample SET gen=99,body=printf('%04096d',i+990000);";
      echo ".output uncommitted";
      echo "SELECT count(*) FROM sample WHERE gen=99;";
      echo ".output stdout";
      i=0;
      while [ ! -f finish ] && [ "$i" -lt 300 ]; do i=$((i+1)); sleep 0.2; done;
      echo "ROLLBACK; PRAGMA wal_checkpoint(TRUNCATE);";
    } | sqlite3 -batch -bail /data/local/tmp/canopy-wal/sample.db;
    echo "$?" > exited;
  ) </dev/null >writer.log 2>&1 &
  echo STARTED;
)"#;

pub fn enabled() -> bool {
    Path::new("wal.enabled").exists()
}

fn wait(s: &mut UnixStream, work: &str, file: &str, expected: &str) -> Result<()> {
    let mut observed = String::new();
    for _ in 0..60 {
        observed = guest(
            s,
            &format!(
                "cd {work} && if [ -s {file} ];then cat {file};elif [ -e exited ];then echo EXIT;tail -3 writer.log;fi"
            ),
        )?;
        if observed == expected {
            return Ok(());
        }
        if observed.starts_with("EXIT") {
            break;
        }
        sleep(Duration::from_millis(200));
    }
    Err(io::Error::other(format!(
        "unexpected writer result for {file}: {observed}"
    )))
}

fn db_size(s: &mut UnixStream, suffix: &str) -> Result<u64> {
    let out = guest(s, &format!("stat -c %s {DIR}/sample.db{suffix}"))?;
    out.parse()
        .map_err(|_| io::Error::other(format!("expected DB file length, got {out}")))
}

fn digest(out: &str) -> Result<String> {
    let d = out.split_whitespace().next().unwrap_or("");
    require(
        d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected WAL file digest",
    )?;
    Ok(d.to_string())
}

fn check_rows(s: &mut UnixStream, generation: u32) -> Result<()> {
    let sql = format!(
        "PRAGMA integrity_check; SELECT count(*),count(DISTINCT i),min(i),max(i) FROM sample; SELECT count(*) FROM sample WHERE gen={generation} AND body=printf('%04096d',i+{generation}*10000) AND length(body)=4096;"
    );
    let reply = exchange(
        s,
        &format!("cd {DIR} && sqlite3 -batch -bail sample.db \"{sql}\" </dev/null 2>&1|cat"),
    )?;
    require(
        reply == "ok\n256|256|1|256\n256",
        &format!("failed SQLite generation {generation}, got {reply}"),
    )
}

fn signal(s: &mut UnixStream, work: &str, file: &str) -> Result<()> {
    require(
        exchange(s, &format!("touch {work}/{file} && echo OK"))? == "OK",
        "failed to signal SQLite writer",
    )
}

fn keep_open(s: &mut UnixStream, generation: u32) -> Result<Value> {
    let work = &work_for(generation);
    let updating = generation > 1;
    if updating {
        check_rows(s, generation - 1)?;
    }
    let update =
        format!("UPDATE sample SET gen={generation},body=printf('%04096d',i+{generation}*10000);");
    // Submit one line so the console cannot split the command at a prompt.
    let script = START
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
        .replace("@WORK@", work)
        .replace("@GEN@", &generation.to_string())
        .replace("@COMMIT@", if updating { &update } else { CREATE });
    let reply = exchange(s, &script)?;
    require(reply == "STARTED", &format!("SQLite test: {reply}"))?;
    wait(s, work, "committed", "wal\n2\n0\n256")?;
    let db = db_size(s, "")?;
    let stable = db_size(s, "-wal")?;
    require(
        (updating || db < 256 * 4096) && stable > 256 * 4096,
        "data must still reside in the WAL",
    )?;
    signal(s, work, "advance")?;
    wait(s, work, "uncommitted", "256")?;
    let pending = db_size(s, "-wal")?;
    require(
        pending > stable + 256 * 1024,
        "expected an uncommitted cache spill",
    )?;
    check_rows(s, generation)?;
    let wal = digest(&guest(s, &format!("sha256sum {DIR}/sample.db-wal"))?)?;
    let version = guest(s, "sqlite3 --version </dev/null 2>&1 |cut -d' ' -f1")?;
    require(version.starts_with("3."), "missing SQLite 3")?;
    Ok(
        json!({"sqlite":version,"journal_mode":"wal","synchronous":"FULL",
    "db_bytes":db,"committed_wal_bytes":stable,"open_transaction_wal_bytes":pending,
    "wal_sha256":wal,"writer_generation":99,"reader_generation":generation,"generation_after":generation}),
    )
}

pub fn before(s: &mut UnixStream, stage: &str) -> Result<Value> {
    if let Some(n) = round(stage)
        && interrupt_test()
    {
        return keep_open(s, n + 1);
    }
    let (current, change) = match stage {
        "first" => return keep_open(s, 1),
        "update" if interrupt_test() => (original_generation(), None),
        "update" => (1, Some(2)),
        "prepare" | "retry" | "verify" => (original_generation(), None),
        "trial" => (1, Some(3)),
        _ => return Err(io::Error::other("unexpected SQLite test stage")),
    };
    let mut record =
        json!({"reader_generation":current,"generation_after":change.unwrap_or(current)});
    if stage == "trial" {
        record["wal_sha256"] = json!(digest(&guest(
            s,
            &format!("sha256sum {DIR}/sample.db-wal")
        )?)?);
        require(
            guest(
                s,
                &format!("cd {DIR} && test ! -e finish && test ! -e exited && cat uncommitted"),
            )? == "256",
            "expected the open transaction image",
        )?;
    }
    check_rows(s, current)?;
    if let Some(next) = change {
        let sql = format!(
            "PRAGMA synchronous=FULL; BEGIN IMMEDIATE; UPDATE sample SET gen={next},body=printf('%04096d',i+{next}*10000); COMMIT;"
        );
        let out = exchange(
            s,
            &format!(
                "cd {DIR} && sqlite3 -batch -bail sample.db \"{sql}\" </dev/null 2>&1 && echo OK"
            ),
        )?;
        require(out == "OK", &format!("SQLite commit failed: {out}"))?;
        check_rows(s, next)?;
    }
    Ok(record)
}

pub fn after(s: &mut UnixStream, stage: &str, root: &str) -> Result<String> {
    // Read only the synthetic WAL copied by the Btrfs ioctl. Never open
    // SQLite on the read-only snapshot and never replace or delete its log.
    let snapshot = digest(&direct::admin(
        s,
        &format!("sha256sum {root}/canopy-wal/sample.db-wal"),
    )?)?;
    if stage == "first" {
        require(
            guest(
                s,
                &format!("cd {DIR} && test ! -e exited && sha256sum sample.db-wal"),
            )?
            .starts_with(&snapshot),
            "writer closed or snapshot differs",
        )?;
        signal(s, DIR, "finish")?;
        wait(s, DIR, "exited", "0")?;
        check_rows(s, 1)?;
    }
    Ok(snapshot)
}

pub fn verify(rows: [&Value; 5]) -> Result<()> {
    let initial = &rows[0]["wal"]["wal_sha256"];
    require(
        initial.is_string() && &rows[3]["wal"]["wal_sha256"] == initial,
        "clone WAL digest mismatch",
    )?;
    for i in [0, 1, 2, 4] {
        require(
            &rows[i]["native_btrfs"]["snapshot_wal_sha256"] == initial,
            "snapshot WAL changed",
        )?;
    }
    Ok(())
}

pub fn interrupt_test() -> bool {
    enabled() && Path::new("interrupt.enabled").is_file()
}

pub fn interrupt(mut vm: Vm, mut shell: UnixStream, mut record: Value) -> Result<Value> {
    use std::os::unix::process::ExitStatusExt;
    let dir = record["name"].as_str().unwrap_or("").to_owned();
    let generation = round(&dir).ok_or_else(|| io::Error::other("wrong interruption name"))? + 1;
    let work = work_for(generation);
    require(
        interrupt_test()
            && record["fs"] == "btrfs"
            && record["wal"]["reader_generation"] == generation
            && record["wal"]["writer_generation"] == 99,
        "unexpected interruption target",
    )?;
    let reply = exchange(
        &mut shell,
        &format!("cd {work} && test ! -e finish && test ! -e exited && cat uncommitted"),
    )?;
    require(
        reply == "256",
        "the second write transaction must still be open",
    )?;
    if let Some(cache) = &vm.1 {
        record["userdata_cache"] = cache.trigger(&mut shell)?;
    }
    // Only the child just created by boot(). No host disk or device, no
    // external PID, no guest sync, filesystem unmount or shutdown request.
    vm.0.kill()?;
    let status = vm.0.wait()?;
    let trace = log(&dir)?;
    require(
        status.signal() == Some(9)
            && has_init(&trace)
            && healthy_kernel(&trace)
            && !trace.contains("reboot: Power down")
            && !trace.contains(":/data opts rw,"),
        "unexpected QEMU termination or kernel diagnostics",
    )?;
    record["clean_shutdown"] = json!(false);
    record["guest_sync_after_commit_requested"] = json!(false);
    record["qemu_sigkill"] = json!(true);
    fs::write(
        format!("{dir}/result.json"),
        serde_json::to_string_pretty(&record)?,
    )?;
    Ok(record)
}

pub fn reopen(s: &mut UnixStream, generation: u32) -> Result<Value> {
    // SQLite might checkpoint on closing the last connection. Measure first,
    // then check committed rows before the test harness writes its new marker.
    let bytes = db_size(s, "-wal")?;
    let wal = digest(&guest(s, &format!("sha256sum {DIR}/sample.db-wal"))?)?;
    check_rows(s, generation)?;
    Ok(
        json!({"wal_bytes_before_open":bytes,"wal_sha256_before_open":wal,
    "committed_generation":generation,"verified_rows":256,"integrity_check":"ok","saw_pending_generation":false}),
    )
}

#[test]
fn cycle_names_are_fixed_and_bounded() {
    assert_eq!(round("cut-12"), Some(12));
    assert_eq!(round("interrupted"), Some(1));
    for bad in [
        "cut-13",
        "cut-00",
        "cut-1",
        "cut-+1",
        "cut-1/",
        "../../cut-01",
    ] {
        assert_eq!(round(bad), None);
    }
}
