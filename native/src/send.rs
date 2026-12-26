// SPDX-License-Identifier: GPL-2.0-only
//! Produce native Btrfs send streams locally, without a staging image or a
//! network connection. Only whole, read-only snapshots of private volumes.
use super::*;
use std::io::{self, Write};

const SEND: u32 = 0x4048_9426;
const VERSION: u64 = 8;
const COMPRESSED: u64 = 16;

fn arguments(protocol: &str, writer: i32, parent: u64) -> Result<[u8; 72]> {
    let mut data = [0u8; 72];
    put64(&mut data, 0, writer as u64);
    put64(&mut data, 24, parent);
    match protocol {
        "v1" => {}
        "v2" => {
            put64(&mut data, 32, VERSION | COMPRESSED);
            put32(&mut data, 40, 2);
        }
        _ => return Err(invalid("unknown send protocol")),
    }
    Ok(data)
}

impl Volume {
    pub fn send_stream(
        &self,
        protocol: &str,
        key: &str,
        uuid: &str,
        base: &[&str],
        out: &mut impl Write,
    ) -> Result<()> {
        self.private()?;
        let (source, info) = self.checked(key, uuid)?;
        let parent = match base {
            [] => None,
            [name, id] => Some(self.checked(name, id)?),
            _ => return Err(invalid("expected one send parent or none")),
        };
        let parent_id = if let Some((_, p)) = &parent {
            if p.id >= info.id || p.uuid == info.uuid {
                return Err(invalid(
                    "choose an older snapshot for an incremental export",
                ));
            }
            p.id
        } else {
            0
        };
        let (mut reader, writer) = Fd::pipe()?;
        let mut args = arguments(protocol, writer.number(), parent_id)?;
        std::thread::scope(|scope| -> Result<()> {
            let sender = std::thread::Builder::new()
                .name("canopy-send".into())
                .spawn_scoped(scope, move || {
                    // SAFETY: btrfs_ioctl_send_args has no userspace clone
                    // array. The validated parent remains open until join.
                    let result = unsafe { source.ioctl(SEND, &mut args) };
                    drop(writer);
                    result
                })?;
            let copied = io::copy(&mut reader, out);
            // If the destination rejects a write, wake the kernel sender.
            drop(reader);
            let sent = sender.join().map_err(|_| bad("send worker stopped"))?;
            let length = copied?;
            sent.ctx("Btrfs send")?;
            if length < 17 {
                return Err(bad("short send stream"));
            }
            out.flush()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn send_args_default_to_v1_with_no_clone_array() {
        let v1 = arguments("v1", 9, 0).unwrap();
        assert_eq!(u64at(&v1, 0), 9);
        assert!(v1[8..].iter().all(|&n| n == 0));
        let v2 = arguments("v2", 10, 257).unwrap();
        assert_eq!(u64at(&v2, 24), 257);
        assert_eq!(u64at(&v2, 32), 24);
        assert_eq!(u32at(&v2, 40), 2);
        assert!(v2[8..24].iter().chain(&v2[44..]).all(|&n| n == 0));
        assert!(arguments("v3", 0, 0).is_err());
    }
}
