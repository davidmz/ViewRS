//! 跨平台单实例运行协调模块（零外部依赖、零 `unsafe`）。
//!
//! 仅在用户开启 `settings.single_instance` 时激活（默认关闭）：
//! - 主实例在 `127.0.0.1:0` 建立回环监听，并将 `port` 与随机 64 位十六进制 `token`
//!   写入用户配置目录的 `instance.lock`；
//! - 后续双击打开图片时，次实例读取 `instance.lock` 并向主实例发送
//!   `<token>\t<path>\n`；收到 `OK\n` 后次实例立即退出；
//! - 若主实例已崩溃遗留过期锁文件，连接超时/拒绝后自动接管成为新主实例。

#[cfg(not(target_os = "macos"))]
use std::collections::hash_map::RandomState;
#[cfg(any(not(target_os = "macos"), test))]
use std::fs;
#[cfg(not(target_os = "macos"))]
use std::hash::{BuildHasher, Hasher};
#[cfg(any(not(target_os = "macos"), test))]
use std::io::Read;
#[cfg(not(target_os = "macos"))]
use std::io::{ErrorKind, Write};
#[cfg(not(target_os = "macos"))]
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
#[cfg(any(not(target_os = "macos"), test))]
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "macos"))]
use std::sync::mpsc::{self, Receiver, Sender};
#[cfg(not(target_os = "macos"))]
use std::thread;
#[cfg(any(not(target_os = "macos"), test))]
use std::time::{Duration, Instant};

#[cfg(not(target_os = "macos"))]
use crate::settings;

#[cfg(any(not(target_os = "macos"), test))]
const MAX_REQUEST_BYTES: usize = 16 * 1024;
#[cfg(any(not(target_os = "macos"), test))]
const MAX_RESPONSE_BYTES: usize = 256;
#[cfg(not(target_os = "macos"))]
const CONNECT_TIMEOUT: Duration = Duration::from_millis(150);
#[cfg(not(target_os = "macos"))]
const IO_TIMEOUT: Duration = Duration::from_millis(300);
#[cfg(not(target_os = "macos"))]
const OWNER_WAIT_TIMEOUT: Duration = Duration::from_millis(500);
#[cfg(not(target_os = "macos"))]
const OWNER_RETRY_INTERVAL: Duration = Duration::from_millis(25);
#[cfg(not(target_os = "macos"))]
const STALE_OWNER_AGE: Duration = Duration::from_secs(2);
#[cfg(not(target_os = "macos"))]
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `instance.lock` 内的连接握手信息。
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct LockInfo {
    port: u16,
    token: String,
}

#[cfg(any(not(target_os = "macos"), test))]
impl LockInfo {
    fn to_file_content(&self) -> String {
        format!("{}\n{}\n", self.port, self.token)
    }

    fn parse(content: &str) -> Option<Self> {
        let mut lines = content.lines().map(str::trim).filter(|l| !l.is_empty());
        let port = lines.next()?.parse::<u16>().ok()?;
        let token = lines.next()?;
        if port == 0 || token.len() < 8 {
            return None;
        }
        Some(Self {
            port,
            token: token.to_owned(),
        })
    }
}

/// 将待转发路径解析为绝对路径（相对路径优先使用 `std::path::absolute`，失败时回退 `fs::canonicalize`）。
#[cfg(any(not(target_os = "macos"), test))]
fn resolve_forward_path(path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    std::path::absolute(path)
        .or_else(|_| fs::canonicalize(path))
        .ok()
}

/// 编码单行 IPC 请求：`<token>\t<path_or_empty>\n`。
///
/// 若路径为非 UTF-8、空串、包含 `\r` / `\n` 或编码后超过 `MAX_REQUEST_BYTES`，返回 `None` 以拒绝转发。
#[cfg(any(not(target_os = "macos"), test))]
fn encode_request(token: &str, path: Option<&Path>) -> Option<String> {
    let payload = match path {
        None => "",
        Some(p) => {
            let s = p.to_str()?;
            if s.is_empty() || s.contains(['\r', '\n']) {
                return None;
            }
            s
        }
    };
    let line = format!("{token}\t{payload}\n");
    (line.len() <= MAX_REQUEST_BYTES).then_some(line)
}

/// 解码单行 IPC 请求并校验结尾换行与令牌；返回 `Some(Option<PathBuf>)` 表示校验通过。
#[cfg(any(not(target_os = "macos"), test))]
fn decode_request(line: &str, expected_token: &str) -> Option<Option<PathBuf>> {
    let without_nl = line.strip_suffix('\n')?;
    let trimmed = without_nl.strip_suffix('\r').unwrap_or(without_nl);
    let (token, rest) = trimmed.split_once('\t')?;
    if token != expected_token || rest.contains(['\r', '\n']) {
        return None;
    }
    if rest.is_empty() {
        Some(None)
    } else {
        Some(Some(PathBuf::from(rest)))
    }
}

/// 识别不触发窗口激活/开图的存活探测请求：`PING\t<token>\n`。
#[cfg(any(not(target_os = "macos"), test))]
fn is_ping_request(line: &str, expected_token: &str) -> bool {
    let Some(without_nl) = line.strip_suffix('\n') else {
        return false;
    };
    let trimmed = without_nl.strip_suffix('\r').unwrap_or(without_nl);
    trimmed
        .strip_prefix("PING\t")
        .is_some_and(|token| token == expected_token)
}

#[cfg(any(not(target_os = "macos"), test))]
fn remaining_before(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
}

/// 从字节流读取以 `\n` 结尾的单行 UTF-8 文本，严格限制最大字节数并遵守总体截止时间。
#[cfg(any(not(target_os = "macos"), test))]
fn read_bounded_line_impl<R: Read>(
    reader: &mut R,
    max_bytes: usize,
    deadline: Option<Instant>,
    mut set_timeout: impl FnMut(&mut R, Duration) -> bool,
) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        if let Some(limit) = deadline {
            let remaining = remaining_before(limit)?;
            if !set_timeout(reader, remaining) {
                return None;
            }
        }
        let max_read = max_bytes.saturating_sub(buf.len()).min(chunk.len());
        if max_read == 0 {
            return None;
        }
        let n = match reader.read(&mut chunk[..max_read]) {
            Ok(0) => return None,
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if let Some(pos) = chunk[..n].iter().position(|&b| b == b'\n') {
            let line_bytes = &chunk[..=pos];
            if buf.len().saturating_add(line_bytes.len()) > max_bytes {
                return None;
            }
            buf.extend_from_slice(line_bytes);
            return String::from_utf8(buf).ok();
        }
        if buf.len().saturating_add(n) >= max_bytes {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(not(target_os = "macos"))]
fn read_bounded_line_from_stream(
    stream: &mut TcpStream,
    max_bytes: usize,
    deadline: Instant,
) -> Option<String> {
    read_bounded_line_impl(stream, max_bytes, Some(deadline), |s, remaining| {
        s.set_read_timeout(Some(remaining)).is_ok()
    })
}

#[cfg(not(target_os = "macos"))]
fn lock_file_paths() -> Option<(PathBuf, PathBuf)> {
    let settings_path = settings::settings_file_path()?;
    let dir = settings_path.parent()?;
    Some((dir.join("instance.lock"), dir.join("instance.owner")))
}

#[cfg(not(target_os = "macos"))]
fn generate_token() -> String {
    let s1 = RandomState::new();
    let s2 = RandomState::new();
    let mut h1 = s1.build_hasher();
    h1.write_u32(std::process::id());
    let mut h2 = s2.build_hasher();
    h2.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

#[cfg(not(target_os = "macos"))]
fn create_private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(err);
        }
    }
    Ok(file)
}

#[cfg(not(target_os = "macos"))]
fn write_private_file_atomic(target: &Path, content: &str) -> std::io::Result<()> {
    let parent = target.parent().ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "lock file path has no parent")
    })?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".instance.lock.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = create_private_file(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(target, fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(target);
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn send_line_and_expect_ok(info: &LockInfo, req: &str) -> bool {
    let deadline = Instant::now() + CONNECT_TIMEOUT + IO_TIMEOUT;
    let Some(connect_timeout) = remaining_before(deadline).map(|d| d.min(CONNECT_TIMEOUT)) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, info.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, connect_timeout) else {
        return false;
    };
    let Some(io_timeout) = remaining_before(deadline) else {
        return false;
    };
    if stream.set_read_timeout(Some(io_timeout)).is_err()
        || stream.set_write_timeout(Some(io_timeout)).is_err()
    {
        return false;
    }
    if stream.write_all(req.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }
    let Some(resp) = read_bounded_line_from_stream(&mut stream, MAX_RESPONSE_BYTES, deadline)
    else {
        return false;
    };
    resp == "OK\n" || resp == "OK\r\n"
}

#[cfg(not(target_os = "macos"))]
fn existing_lock_alive(lock_path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(lock_path) else {
        return false;
    };
    let Some(info) = LockInfo::parse(&raw) else {
        return false;
    };
    let ping = format!("PING\t{}\n", info.token);
    send_line_and_expect_ok(&info, &ping)
}

#[cfg(not(target_os = "macos"))]
enum ForwardOutcome {
    Forwarded,
    Declined,
    Unavailable,
}

#[cfg(not(target_os = "macos"))]
fn try_forward_once(lock_path: &Path, path: Option<&Path>) -> ForwardOutcome {
    let resolved = match path {
        None => None,
        Some(p) => match resolve_forward_path(p) {
            Some(abs) => Some(abs),
            None => return ForwardOutcome::Declined,
        },
    };
    let Some(probe_info) = fs::read_to_string(lock_path)
        .ok()
        .and_then(|raw| LockInfo::parse(&raw))
    else {
        return ForwardOutcome::Unavailable;
    };
    let Some(req) = encode_request(&probe_info.token, resolved.as_deref()) else {
        return ForwardOutcome::Declined;
    };
    if send_line_and_expect_ok(&probe_info, &req) {
        ForwardOutcome::Forwarded
    } else {
        ForwardOutcome::Unavailable
    }
}

/// 尝试将打开请求转发给已在运行的 ViewRS 主实例。
///
/// 返回 `true` 表示主实例已成功接收并确认（当前进程应立即退出）。
#[cfg(not(target_os = "macos"))]
pub fn try_forward_to_existing(path: Option<&Path>) -> bool {
    let Some((lock_path, owner_path)) = lock_file_paths() else {
        return false;
    };
    let retry_deadline = Instant::now() + OWNER_WAIT_TIMEOUT;
    loop {
        match try_forward_once(&lock_path, path) {
            ForwardOutcome::Forwarded => return true,
            ForwardOutcome::Declined => return false,
            ForwardOutcome::Unavailable => {
                if !owner_path.exists() {
                    return false;
                }
                let Some(remaining) = remaining_before(retry_deadline) else {
                    return false;
                };
                thread::sleep(remaining.min(OWNER_RETRY_INTERVAL));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct OwnerLockGuard {
    path: PathBuf,
}

#[cfg(not(target_os = "macos"))]
impl Drop for OwnerLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(not(target_os = "macos"))]
fn owner_lock_is_stale(owner_path: &Path, lock_path: &Path) -> bool {
    let Ok(meta) = fs::metadata(owner_path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(age) = modified.elapsed() else {
        return false;
    };
    age >= STALE_OWNER_AGE && !existing_lock_alive(lock_path)
}

#[cfg(not(target_os = "macos"))]
fn acquire_owner_lock(owner_path: &Path, lock_path: &Path) -> Option<OwnerLockGuard> {
    let deadline = Instant::now() + OWNER_WAIT_TIMEOUT;
    loop {
        match create_private_file(owner_path) {
            Ok(_file) => {
                return Some(OwnerLockGuard {
                    path: owner_path.to_path_buf(),
                });
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                if owner_lock_is_stale(owner_path, lock_path) {
                    let _ = fs::remove_file(owner_path);
                    continue;
                }
                let remaining = remaining_before(deadline)?;
                thread::sleep(remaining.min(OWNER_RETRY_INTERVAL));
            }
            Err(_) => return None,
        }
    }
}

/// 主实例单实例锁守卫与消息接收端；Drop 时清理自己的 `instance.lock`。
#[cfg(not(target_os = "macos"))]
pub struct SingleInstanceServer {
    pub receiver: Receiver<Option<PathBuf>>,
    lock_path: PathBuf,
    token: String,
}

#[cfg(not(target_os = "macos"))]
impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        if let Ok(content) = fs::read_to_string(&self.lock_path)
            && LockInfo::parse(&content).is_some_and(|info| info.token == self.token)
        {
            let _ = fs::remove_file(&self.lock_path);
        }
    }
}

/// 启动主实例回环监听器并写入 `instance.lock`。
#[cfg(not(target_os = "macos"))]
pub fn start_server() -> Option<SingleInstanceServer> {
    let (lock_path, owner_path) = lock_file_paths()?;
    if let Some(parent) = lock_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let _owner_guard = acquire_owner_lock(&owner_path, &lock_path)?;
    if existing_lock_alive(&lock_path) {
        return None;
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = generate_token();
    let info = LockInfo {
        port,
        token: token.clone(),
    };
    if write_private_file_atomic(&lock_path, &info.to_file_content()).is_err() {
        return None;
    }

    let (tx, rx): (Sender<Option<PathBuf>>, Receiver<Option<PathBuf>>) = mpsc::channel();
    let expected_token = token.clone();
    let _ = thread::Builder::new()
        .name("viewrs-single-instance".to_owned())
        .spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let deadline = Instant::now() + IO_TIMEOUT;
                let Some(init_timeout) = remaining_before(deadline) else {
                    continue;
                };
                if stream.set_read_timeout(Some(init_timeout)).is_err()
                    || stream.set_write_timeout(Some(init_timeout)).is_err()
                {
                    continue;
                }
                let Some(line) =
                    read_bounded_line_from_stream(&mut stream, MAX_REQUEST_BYTES, deadline)
                else {
                    continue;
                };
                if is_ping_request(&line, &expected_token) {
                    if let Some(write_timeout) = remaining_before(deadline)
                        && stream.set_write_timeout(Some(write_timeout)).is_ok()
                    {
                        let _ = stream.write_all(b"OK\n");
                        let _ = stream.flush();
                    }
                    continue;
                }
                if let Some(maybe_path) = decode_request(&line, &expected_token) {
                    let Some(write_timeout) = remaining_before(deadline) else {
                        continue;
                    };
                    if stream.set_write_timeout(Some(write_timeout)).is_err() {
                        continue;
                    }
                    if stream.write_all(b"OK\n").is_ok()
                        && stream.flush().is_ok()
                        && tx.send(maybe_path).is_err()
                    {
                        break;
                    }
                }
            }
        });

    Some(SingleInstanceServer {
        receiver: rx,
        lock_path,
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_info_roundtrips_and_rejects_invalid() {
        let info = LockInfo {
            port: 54321,
            token: "deadbeefcafebabe0123456789abcdef".to_owned(),
        };
        let raw = info.to_file_content();
        assert_eq!(LockInfo::parse(&raw), Some(info));
        assert_eq!(LockInfo::parse("0\nabcdef123456\n"), None);
        assert_eq!(LockInfo::parse("12345\nshort\n"), None);
        assert_eq!(LockInfo::parse("notaport\nabcdef123456\n"), None);
    }

    #[test]
    fn request_encode_decode_checks_token_and_preserves_utf8_paths() {
        let tok = "deadbeefcafebabe";
        let path = Path::new(r"D:\图片集\测试 风景.png");
        let encoded = encode_request(tok, Some(path)).expect("encode utf8 path");
        assert_eq!(
            decode_request(&encoded, tok),
            Some(Some(path.to_path_buf()))
        );
        assert_eq!(decode_request(&encoded, "wrongtoken"), None);
        assert_eq!(decode_request(encoded.trim_end_matches('\n'), tok), None);

        let empty = encode_request(tok, None).expect("encode empty activation");
        assert_eq!(decode_request(&empty, tok), Some(None));
        assert!(is_ping_request(&format!("PING\t{tok}\n"), tok));
        assert!(!is_ping_request(&format!("PING\t{tok}"), tok));
        assert!(!is_ping_request("PING\twrong\n", tok));
    }

    #[test]
    fn encode_request_rejects_newlines_empty_and_non_utf8_paths() {
        let tok = "deadbeefcafebabe";
        assert_eq!(encode_request(tok, Some(Path::new(""))), None);
        assert_eq!(encode_request(tok, Some(Path::new("a\nb.png"))), None);
        assert_eq!(encode_request(tok, Some(Path::new("a\rb.png"))), None);
        assert_eq!(decode_request(&format!("{tok}\ta\nb.png\n"), tok), None);

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let non_utf8 = Path::new(OsStr::from_bytes(b"/tmp/\xff.png"));
            assert_eq!(encode_request(tok, Some(non_utf8)), None);
        }
        #[cfg(windows)]
        {
            use std::ffi::OsString;
            use std::os::windows::ffi::OsStringExt;
            let non_utf8 = PathBuf::from(OsString::from_wide(&[0xd800, u16::from(b'a')]));
            assert_eq!(encode_request(tok, Some(&non_utf8)), None);
        }

        let resolved =
            resolve_forward_path(Path::new("relative/sample.png")).expect("resolve relative path");
        assert!(resolved.is_absolute());
        assert!(resolved.ends_with(Path::new("relative/sample.png")));
    }

    #[test]
    fn read_bounded_line_enforces_cap_newline_and_deadline() {
        let read_str = |bytes: &[u8], cap: usize, deadline: Option<Instant>| {
            let mut slice = bytes;
            read_bounded_line_impl(&mut slice, cap, deadline, |_, _| true)
        };

        assert_eq!(
            read_str(b"OK\n", MAX_RESPONSE_BYTES, None),
            Some("OK\n".to_owned())
        );
        assert_eq!(read_str(b"1234\n", 5, None), Some("1234\n".to_owned()));
        assert_eq!(read_str(b"12345\n", 5, None), None);
        assert_eq!(read_str(b"123456", 5, None), None);
        assert_eq!(read_str(b"no-newline", MAX_REQUEST_BYTES, None), None);
        assert_eq!(read_str(b"bad\xff\n", 16, None), None);
        let expired = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        assert_eq!(read_str(b"OK\n", MAX_RESPONSE_BYTES, Some(expired)), None);

        let oversized_req = vec![b'x'; MAX_REQUEST_BYTES + 1];
        assert_eq!(read_str(&oversized_req, MAX_REQUEST_BYTES, None), None);
    }
}
