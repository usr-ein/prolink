// SPDX-License-Identifier: GPL-3.0-only

//! Choosing the dedicated USB Ethernet interface for the RX3 computer source.

use std::collections::BTreeSet;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;

use crate::{Error, Interface, Result};

pub(crate) fn dedicated(name: &str) -> Result<Interface> {
    if name.trim().is_empty() {
        return Err(Error::LinkExport("name the dedicated RX3 adapter"));
    }
    select(name, Interface::list()?, &wired_names()?)
}

fn select(name: &str, rows: Vec<Interface>, wired: &BTreeSet<String>) -> Result<Interface> {
    if !wired.contains(name) {
        return Err(Error::LinkExport(
            "the named adapter must be active wired Ethernet",
        ));
    }
    let mut matching = rows.into_iter().filter(|row| row.name == name);
    match (matching.next(), matching.next()) {
        (Some(only), None) => Ok(only),
        _ => Err(Error::LinkExport(
            "the named adapter must have exactly one IPv4 address",
        )),
    }
}

/// Names of physical wired adapters that currently have carrier.
// Only Linux cannot fail; macOS runs a process and other platforms are refused.
#[allow(clippy::unnecessary_wraps)]
fn wired_names() -> Result<BTreeSet<String>> {
    #[cfg(target_os = "linux")]
    {
        Ok(wired_names_in(Path::new("/sys/class/net")))
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/sbin/ifconfig")
            .arg("-a")
            .output()
            .map_err(Error::io("listing adapters with ifconfig"))?;
        if !output.status.success() {
            return Err(Error::LinkExport("cannot read adapter status"));
        }
        Ok(wired_names_from_ifconfig(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(Error::LinkExport(
            "no supported wired adapter selector on this platform",
        ))
    }
}

/// Linux: sysfs entries that are real, non-wireless Ethernet with carrier.
///
/// An unreadable entry (unplugged or removed mid-listing) is skipped; a route
/// is never guessed.
#[cfg(any(target_os = "linux", test))]
fn wired_names_in(root: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return names;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.join("device").exists()
            || path.join("wireless").exists()
            || path.join("phy80211").exists()
        {
            continue;
        }
        let read = |file: &str| std::fs::read_to_string(path.join(file)).ok();
        let is_wired = read("type").is_some_and(|text| text.trim() == "1")
            && read("carrier").is_some_and(|text| text.trim() == "1");
        if is_wired && let Some(name) = entry.file_name().to_str() {
            names.insert(name.to_owned());
        }
    }
    names
}

/// macOS: `enN` blocks of `ifconfig -a` with a wired media line and an active
/// link. Wi-Fi reports `IEEE 802.11` media, which never contains `base`.
#[cfg(any(target_os = "macos", test))]
fn wired_names_from_ifconfig(text: &str) -> BTreeSet<String> {
    fn flush(name: Option<&str>, wired_media: bool, active: bool, out: &mut BTreeSet<String>) {
        if let Some(name) = name
            && wired_media
            && active
        {
            out.insert(name.to_owned());
        }
    }

    let mut names = BTreeSet::new();
    let mut current: Option<&str> = None;
    let (mut wired_media, mut active) = (false, false);
    for line in text.lines() {
        if let Some((head, _)) = line.split_once(": flags=")
            && !head.is_empty()
            && head.chars().all(|c| c.is_ascii_alphanumeric())
        {
            flush(current, wired_media, active, &mut names);
            let is_en = head
                .strip_prefix("en")
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
            current = is_en.then_some(head);
            (wired_media, active) = (false, false);
            continue;
        }
        let line = line.trim();
        if let Some(media) = line.strip_prefix("media:") {
            wired_media |= media
                .to_ascii_lowercase()
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .any(|word| {
                    word.starts_with(|c: char| c.is_ascii_digit()) && word.contains("base")
                });
        } else if line == "status: active" {
            active = true;
        }
    }
    flush(current, wired_media, active, &mut names);
    names
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::path::PathBuf;

    use prolink_proto::MacAddress;

    use super::*;

    /// A directory of this test's own, removed when it drops.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "prolink-adapters-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("scratch directory");
            Self(path)
        }

        /// Make `name` with the given sub-directories and files.
        fn adapter(&self, name: &str, dirs: &[&str], files: &[(&str, &str)]) {
            let base = self.0.join(name);
            std::fs::create_dir_all(&base).expect("adapter directory");
            for dir in dirs {
                std::fs::create_dir_all(base.join(dir)).expect("adapter subdirectory");
            }
            for (file, content) in files {
                std::fs::write(base.join(file), content).expect("adapter file");
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sysfs_keeps_wired_ethernet_with_carrier() {
        let root = Scratch::new();
        root.adapter("eth0", &["device"], &[("type", "1\n"), ("carrier", "1\n")]);
        root.adapter(
            "wlan0",
            &["device", "wireless"],
            &[("type", "1\n"), ("carrier", "1\n")],
        );
        root.adapter("eth1", &["device"], &[("type", "1\n"), ("carrier", "0\n")]);
        root.adapter("veth0", &[], &[("type", "1\n"), ("carrier", "1\n")]);

        let names = wired_names_in(&root.0);
        assert_eq!(names, BTreeSet::from(["eth0".to_owned()]));
    }

    #[test]
    fn ifconfig_keeps_active_wired_media_only() {
        let text = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tether aa:bb:cc:dd:ee:00
\tinet 169.254.1.2 netmask 0xffff0000 broadcast 169.254.255.255
\tmedia: autoselect (1000baseT <full-duplex>)
\tstatus: active
en1: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tether aa:bb:cc:dd:ee:01
\tmedia: autoselect
\tstatus: active
\tmedia: IEEE 802.11 Wi-Fi
en5: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tether aa:bb:cc:dd:ee:05
\tmedia: autoselect (none)
\tstatus: inactive
";
        let names = wired_names_from_ifconfig(text);
        assert_eq!(names, BTreeSet::from(["en0".to_owned()]));
    }

    fn row(name: &str, last: u8) -> Interface {
        Interface {
            name: name.to_owned(),
            index: 1,
            ip: Ipv4Addr::new(169, 254, 1, last),
            netmask: Ipv4Addr::new(255, 255, 0, 0),
            mac: MacAddress([2, 0, 0, 0, 0, 1]),
        }
    }

    #[test]
    fn the_named_adapter_must_be_wired_and_unambiguous() {
        let names = BTreeSet::from(["eth0".to_owned(), "eth1".to_owned()]);
        let rows = vec![
            row("eth0", 1),
            row("eth0", 2),
            row("eth1", 3),
            row("wlan0", 4),
        ];
        assert!(select("eth0", rows.clone(), &names).is_err());
        assert!(select("wlan0", rows.clone(), &names).is_err());
        assert!(select("unused", rows.clone(), &names).is_err());
        assert_eq!(select("eth1", rows, &names).unwrap(), row("eth1", 3));
    }
}
