//! Minimal Discord local IPC Rich Presence client for macOS and Unix desktops.
use std::{io::{Read, Write}, os::unix::net::UnixStream, path::PathBuf, sync::{atomic::{AtomicBool, Ordering}, Arc}, thread, time::Duration};

pub fn start(app_id: String, enabled: bool) -> Arc<AtomicBool> {
    let running = Arc::new(AtomicBool::new(enabled));
    let flag = running.clone();
    thread::spawn(move || {
        while flag.load(Ordering::Relaxed) {
            if let Some(mut socket) = connect() {
                if handshake(&mut socket, &app_id).is_ok() {
                    let activity = serde_json::json!({"cmd":"SET_ACTIVITY","args":{"pid":std::process::id(),"activity":{"details":"Browsing with Patina","state":"Privacy-focused browsing"}},"nonce":"patina-1"});
                    let _ = send(&mut socket, 1, activity.to_string().as_bytes());
                    while flag.load(Ordering::Relaxed) { thread::sleep(Duration::from_millis(500)); }
                    let clear = serde_json::json!({"cmd":"SET_ACTIVITY","args":{"pid":std::process::id(),"activity":null},"nonce":"patina-clear"});
                    let _ = send(&mut socket, 1, clear.to_string().as_bytes());
                }
            }
            thread::sleep(Duration::from_secs(5));
        }
    });
    running
}

fn connect() -> Option<UnixStream> {
    let mut paths = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") { paths.push(PathBuf::from(runtime).join("discord-ipc-0")); }
    for i in 0..10 { paths.push(PathBuf::from(format!("/tmp/discord-ipc-{i}"))); }
    paths.into_iter().find_map(|p| UnixStream::connect(p).ok())
}
fn handshake(s: &mut UnixStream, app: &str) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    let body = serde_json::json!({"v":1,"client_id":app});
    send(s, 0, body.to_string().as_bytes())?;
    let mut header=[0u8;8]; s.read_exact(&mut header)?;
    let len=u32::from_le_bytes([header[4],header[5],header[6],header[7]]) as usize;
    let mut reply=vec![0;len]; s.read_exact(&mut reply)?;
    Ok(())
}
fn send(s:&mut UnixStream, opcode:u32, body:&[u8])->std::io::Result<()> {
    s.write_all(&opcode.to_le_bytes())?; s.write_all(&(body.len() as u32).to_le_bytes())?; s.write_all(body)?; s.flush()
}
