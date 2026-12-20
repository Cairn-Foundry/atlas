// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One client per factory: a second launch shows the window of the first, then ends.
//!
//! The first one listens on a port of the machine, written in the folder of Atlas, and answers with
//! its own name: the number may be that of a client that ended, taken since by another program.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use async_channel::Receiver;

const PORT_FILE: &str = "desktop.port";
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);

fn name_of(home: &Path) -> Vec<u8> {
    format!("atlas-desktop {}\n", home.display()).into_bytes()
}

/// None when another client already runs on this home, which was asked to show itself; else what
/// tells of the launches to come.
pub fn claim(home: &Path) -> Option<Receiver<()>> {
    if is_answered(home) {
        return None;
    }
    let (sender, receiver) = async_channel::unbounded();
    match listen(home) {
        Ok(listener) => {
            let name = name_of(home);
            std::thread::spawn(move || {
                for mut launch in listener.incoming().flatten() {
                    if launch.write_all(&name).is_ok() && sender.send_blocking(()).is_err() {
                        return;
                    }
                }
            });
        }
        Err(error) => eprintln!("[atlas] single instance not ensured: {error}"),
    }
    Some(receiver)
}

fn listen(home: &Path) -> io::Result<TcpListener> {
    fs::create_dir_all(home)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    fs::write(home.join(PORT_FILE), listener.local_addr()?.port().to_string())?;
    Ok(listener)
}

/// Connecting proves nothing: a process started by a client that ended, such as the daemon, may
/// have inherited the socket and keep it open.
fn is_answered(home: &Path) -> bool {
    let Some(port) = fs::read_to_string(home.join(PORT_FILE))
        .ok()
        .and_then(|port| port.trim().parse::<u16>().ok())
    else {
        return false;
    };
    let name = name_of(home);
    let mut answer = vec![0; name.len()];
    TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), ANSWER_TIMEOUT).is_ok_and(|mut stream| {
        stream.set_read_timeout(Some(ANSWER_TIMEOUT)).is_ok()
            && stream.read_exact(&mut answer).is_ok()
            && answer == name
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launch_hands_over_to_the_first() {
        let home = tempfile::tempdir().expect("a folder");
        let launches = claim(home.path()).expect("the first client");
        assert!(claim(home.path()).is_none());
        assert!(launches.recv_blocking().is_ok());
    }

    #[test]
    fn a_port_left_behind_does_not_lock_the_factory() {
        let home = tempfile::tempdir().expect("a folder");
        drop(listen(home.path()).expect("a port"));
        assert!(claim(home.path()).is_some());
    }

    #[test]
    fn a_port_taken_by_another_program_does_not_lock_the_factory() {
        let (home, other) = (
            tempfile::tempdir().expect("a folder"),
            tempfile::tempdir().expect("a folder"),
        );
        let _other_factory = claim(other.path()).expect("the client of another factory");
        fs::copy(other.path().join(PORT_FILE), home.path().join(PORT_FILE)).expect("a copy");
        assert!(claim(home.path()).is_some());
    }
}
