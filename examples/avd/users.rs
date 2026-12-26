// SPDX-License-Identifier: GPL-2.0-only
//! Background secondary user on this throwaway, non-networked SDK image.
//! Never request a foreground switch, credential changes or user removal.
use super::*;

fn command(s: &mut UnixStream, cmd: &str) -> Result<String> {
    // No retry of a mutating command after a serial timeout.
    exchange(s, &format!("{cmd} </dev/null 2>&1 |cat"))
}
fn start(s: &mut UnixStream) -> Result<()> {
    let reply = command(s, "am start-user -w 10")?;
    require(
        reply.contains("Success: user started"),
        &format!("secondary start: {reply}"),
    )?;
    require(
        command(s, "am get-started-user-state 10")? == "RUNNING_UNLOCKED",
        "secondary user not unlocked",
    )
}
pub fn exercise(s: &mut UnixStream, stage: &str, policy: &str) -> Result<Value> {
    let server = guest(s, "pidof system_server")?;
    require(
        !server.is_empty()
            && guest(s, "getprop ro.boot.qemu")? == "1"
            && guest(s, "getprop ro.boot.serialno")? == "CANOPYEMU",
        "wrong SDK console",
    )?;
    s.set_read_timeout(Some(Duration::from_secs(45)))?;
    let result = (|| {
        if stage == "first" {
            let created = command(s, "pm create-user CanopyTrial")?;
            require(
                created == "Success: created user id 10",
                &format!("secondary user creation: {created}"),
            )?;
        }
        require(
            command(s, "pm list users")?.contains("UserInfo{10:CanopyTrial:"),
            "missing user after remount",
        )?;
        start(s)?;
        command(s, "am stop-user -w 10")?;
        require(
            command(s, "am get-started-user-state 10")?.contains("not started"),
            "secondary user not stopped",
        )?;
        start(s)?;
        for dir in ["system_de", "user_de", "system_ce", "user"] {
            // Record policy modes and flags only. Do not collect identifiers.
            let line = guest(
                s,
                &format!(
                    "logcat -d -v raw -s vold:I | grep -F 'Verified that /data/{dir}/10 has the encryption policy ' | grep -o 'v2 modes [0-9]/[0-9] flags 0x[[:xdigit:]]*' | tail -1"
                ),
            )?;
            require(
                line == policy,
                &format!("secondary user {dir}: expected {policy}, observed {line}"),
            )?;
        }
        require(
            command(s, "am get-current-user")? == "0"
                && command(s, "am get-started-user-state 0")? == "RUNNING_UNLOCKED"
                && guest(s, "pidof system_server")? == server,
            "primary state changed during background test",
        )?;
        Ok(
            json!({"user10":"RUNNING_UNLOCKED","created":stage=="first","foreground_user":0,
            "stopped_and_restarted":true,"verified_de_and_ce":true,"policy":policy,"system_server_unchanged":true}),
        )
    })();
    s.set_read_timeout(Some(Duration::from_secs(4)))?;
    result
}
