//! 构建脚本：
//! - 在所有平台解析更新源配置（GitHub 仓库与可选镜像地址），通过 `cargo:rustc-env` 注入编译期常量。
//! - Windows 构建时自动将 `assets/icon.ico` 嵌入 `viewrs.exe`（任务栏 / Alt+Tab / 文件资源管理器）。
//!
//! macOS 与 Linux 构建时自动跳过图标嵌入，不引入任何额外编译依赖。

const DEFAULT_GITHUB_REPO: &str = "davidmz/ViewRS";
const LEGACY_MIRROR_REPO: &str = "pandaJS404/ViewRS";
const LEGACY_MIRROR_BASE: &str = "https://dl.942159879.xyz";
const LEGACY_MIRROR_HOST: &str = "dl.942159879.xyz";

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    resolve_update_source();

    #[cfg(windows)]
    {
        let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        if target_os == "windows" {
            let icon_path = std::path::Path::new("assets/icon.ico");
            if !icon_path.is_file() {
                println!(
                    "cargo:warning=未找到应用图标 {}，跳过 Windows exe 图标嵌入",
                    icon_path.display()
                );
                return;
            }
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "ViewRS");
            res.set("FileDescription", "ViewRS Image Viewer");
            if let Err(err) = res.compile() {
                println!("cargo:warning=嵌入 Windows 应用图标失败：{err}");
            }
        }
    }
}

/// 解析更新源配置并注入编译期环境变量（所有平台均执行）。
fn resolve_update_source() {
    println!("cargo:rerun-if-env-changed=VIEWRS_GITHUB_REPO");
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    println!("cargo:rerun-if-env-changed=VIEWRS_UPDATE_MIRROR_BASE");

    let repo = resolve_repo();
    let (mirror_base, mirror_host) = resolve_mirror(&repo);

    println!("cargo:rustc-env=VIEWRS_UPDATE_GITHUB_REPO={repo}");
    println!("cargo:rustc-env=VIEWRS_UPDATE_MIRROR_BASE={mirror_base}");
    println!("cargo:rustc-env=VIEWRS_UPDATE_MIRROR_HOST={mirror_host}");
}

/// 解析目标 GitHub 仓库：优先 `VIEWRS_GITHUB_REPO`，其次 CI 注入的 `GITHUB_REPOSITORY`，否则回退默认仓库。
fn resolve_repo() -> String {
    let candidate = non_empty_env("VIEWRS_GITHUB_REPO")
        .or_else(|| non_empty_env("GITHUB_REPOSITORY"))
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_owned());
    if is_valid_github_repo(&candidate) {
        candidate
    } else {
        println!(
            "cargo:warning=无效的 GitHub 仓库配置 `{candidate}`（需为 owner/name 形式），已回退到 {DEFAULT_GITHUB_REPO}"
        );
        DEFAULT_GITHUB_REPO.to_owned()
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// 校验 `owner/name`：仅一个 `/`、两段非空、仅 ASCII `[A-Za-z0-9._-]` 且不含 `..`。
fn is_valid_github_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && segment != "."
            && !segment.contains("..")
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    valid_segment(owner) && valid_segment(name)
}

/// 解析可选更新镜像基地址与主机名；未显式配置时仅原上游仓库保留历史镜像，避免分叉误用第三方镜像。
fn resolve_mirror(repo: &str) -> (String, String) {
    let raw = match std::env::var("VIEWRS_UPDATE_MIRROR_BASE") {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => {
            if repo.eq_ignore_ascii_case(LEGACY_MIRROR_REPO) {
                return (LEGACY_MIRROR_BASE.to_owned(), LEGACY_MIRROR_HOST.to_owned());
            }
            return (String::new(), String::new());
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            println!(
                "cargo:warning=VIEWRS_UPDATE_MIRROR_BASE 不是有效的 UTF-8 字符串，已禁用更新镜像"
            );
            return (String::new(), String::new());
        }
    };

    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }

    match parse_mirror_base(trimmed) {
        Some((base, host)) => (base.to_owned(), host.to_owned()),
        None => {
            println!(
                "cargo:warning=无效的 VIEWRS_UPDATE_MIRROR_BASE `{trimmed}`（需为不含用户信息与路径穿越的 https:// 地址），已禁用更新镜像"
            );
            (String::new(), String::new())
        }
    }
}

/// 校验镜像基地址并提取主机名（去除可选的合法 `:port`）。
fn parse_mirror_base(base: &str) -> Option<(&str, &str)> {
    if !base.starts_with("https://")
        || base.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        || base.contains('@')
        || base.contains('?')
        || base.contains('#')
        || base.contains("/..")
        || base.contains("\\..")
    {
        return None;
    }
    let rest = &base["https://".len()..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host.is_empty() || host.contains(':') {
        return None;
    }
    if let Some(port) = port
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || !port.parse::<u16>().is_ok_and(|n| n > 0))
    {
        return None;
    }
    Some((base, host))
}
