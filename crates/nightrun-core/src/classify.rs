//! Classification heuristics for developer ports, Windows system processes,
//! common service labels, and project hints extracted from CWD / command lines.
use crate::model::{Protocol, TcpState};

const SYSTEM_PROCESS_NAMES: &[&str] = &[
    "system",
    "system idle process",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsm.exe",
    "svchost.exe",
    "spoolsv.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "audiodg.exe",
    "dashost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "explorer.exe",
    "searchhost.exe",
    "searchindexer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "runtimebroker.exe",
    "applicationframehost.exe",
    "ctfmon.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "smartscreen.exe",
    "conhost.exe",
    "wudfhost.exe",
    "dllhost.exe",
    "wmiprvse.exe",
    "trustedinstaller.exe",
    "tiworker.exe",
    "aggregatorhost.exe",
    "memory compression",
    "vmmem",
    "jhi_service.exe",
    "igfxcuiservice.exe",
    "nvdisplay.container.exe",
    "wlanext.exe",
    "unsecapp.exe",
];

const DEV_PROCESS_NAMES: &[&str] = &[
    "node.exe",
    "node",
    "deno.exe",
    "bun.exe",
    "python.exe",
    "python3.exe",
    "pythonw.exe",
    "uvicorn.exe",
    "gunicorn",
    "cargo.exe",
    "rustc.exe",
    "go.exe",
    "java.exe",
    "javaw.exe",
    "dotnet.exe",
    "iisexpress.exe",
    "php.exe",
    "ruby.exe",
    "nginx.exe",
    "httpd.exe",
    "caddy.exe",
    "postgres.exe",
    "mysqld.exe",
    "mariadbd.exe",
    "sqlservr.exe",
    "mongod.exe",
    "redis-server.exe",
    "valkey-server.exe",
    "memurai.exe",
    "docker.exe",
    "com.docker.backend.exe",
    "wslrelay.exe",
    "wslhost.exe",
    "cloudflared.exe",
    "ngrok.exe",
    "esbuild.exe",
    "vite.exe",
    "webpack.exe",
    "tailwindcss.exe",
    "air.exe",
    "watchexec.exe",
    "tauri-cli.exe",
    "trunk.exe",
    "flutter_tester.exe",
    "dart.exe",
    "adb.exe",
    "code.exe",
    "cursor.exe",
    "windsurf.exe",
];

const WINDOWS_NOISE_PORTS: &[u16] = &[135, 137, 138, 139, 445, 5040, 7680, 5353, 5355, 1900, 3702];

/// Returns true if a process name / PID / exe path looks like a Windows OS process.
pub fn is_system_process(pid: u32, name: &str, exe_path: &str) -> bool {
    if pid == 0 || pid == 4 {
        return true;
    }
    let lower_name = name.trim().to_ascii_lowercase();
    if SYSTEM_PROCESS_NAMES.contains(&lower_name.as_str()) {
        return true;
    }
    if !exe_path.is_empty() {
        let lower_path = exe_path.replace('/', "\\").to_ascii_lowercase();
        // If it lives inside C:\Windows\System32 or SysWOW64 and isn't a known dev tool, treat as system.
        if (lower_path.contains("\\windows\\system32\\")
            || lower_path.contains("\\windows\\syswow64\\")
            || lower_path.contains("\\windows\\winsxs\\"))
            && !is_known_dev_process(&lower_name)
        {
            return true;
        }
    }
    false
}

pub fn is_known_dev_process(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    DEV_PROCESS_NAMES.contains(&lower.as_str())
        || lower.starts_with("python3")
        || lower.ends_with("-server.exe")
        || lower.contains("devserver")
}

/// Heuristic determining whether a port entry belongs in the "Dev Only" view.
pub fn is_dev_port(
    port: u16,
    protocol: Protocol,
    state: TcpState,
    pid: u32,
    process_name: &str,
    exe_path: &str,
    is_system: bool,
) -> bool {
    if pid == 0 || pid == 4 {
        return false;
    }
    if is_known_dev_process(process_name) {
        return state.is_listening() || (protocol == Protocol::Tcp && port < 49152);
    }
    if is_system {
        return false;
    }
    if WINDOWS_NOISE_PORTS.contains(&port) {
        return false;
    }
    // Windows dynamic/ephemeral RPC range (49152..=65535) is usually OS noise unless listening from non-system
    if port >= 49152 {
        return state.is_listening()
            && !exe_path.is_empty()
            && !exe_path.to_ascii_lowercase().contains("\\windows\\");
    }
    // Listening non-system ports under 49152 are very likely developer/local services
    if state.is_listening() {
        return true;
    }
    // Common dev ports even if established/other
    common_port_label(port).is_some()
}

/// Friendly label for well-known developer & infrastructure ports.
pub fn common_port_label(port: u16) -> Option<&'static str> {
    Some(match port {
        22 => "SSH",
        53 => "DNS",
        80 => "HTTP",
        443 => "HTTPS",
        1080 => "SOCKS",
        1433 => "SQL Server",
        1521 => "Oracle",
        2375 | 2376 => "Docker",
        3000 => "Dev Web (3000)",
        3001 => "Dev Web / API",
        3306 => "MySQL",
        3389 => "RDP",
        4000 => "GraphQL / Dev",
        4200 => "Angular",
        4321 => "Astro",
        5000 => "Flask / .NET",
        5001 => ".NET HTTPS",
        5173 | 5174 => "Vite",
        5432 | 5433 => "PostgreSQL",
        5500 => "Live Server",
        5672 => "RabbitMQ",
        5900 => "VNC",
        6379 | 6380 => "Redis",
        7000 | 7001 => "Dev Service",
        8000 => "Django / FastAPI",
        8080 => "HTTP Alt / Dev",
        8081 => "Metro / Dev",
        8443 => "HTTPS Alt",
        8888 => "Jupyter",
        9000 => "MinIO / PHP-FPM",
        9090 => "Prometheus",
        9200 => "Elasticsearch",
        9222 | 9229 => "Debugger",
        9443 => "HTTPS Alt",
        11434 => "Ollama",
        15672 => "RabbitMQ UI",
        27017 | 27018 => "MongoDB",
        _ => return None,
    })
}

/// Extracts a concise project or script hint from a process's command line and CWD.
pub fn project_hint(process_name: &str, cmdline: &str, cwd: &str, exe_path: &str) -> String {
    let lower_cmd = cmdline.to_ascii_lowercase();

    // Look for recognizable dev script / framework patterns in command line.
    let markers = [
        ("vite", "vite"),
        ("next dev", "next dev"),
        ("next start", "next start"),
        ("nuxt", "nuxt"),
        ("astro", "astro"),
        ("uvicorn", "uvicorn"),
        ("gunicorn", "gunicorn"),
        ("manage.py runserver", "django runserver"),
        ("flask run", "flask"),
        ("cargo run", "cargo run"),
        ("ng serve", "angular"),
        ("webpack", "webpack"),
        ("esbuild", "esbuild"),
        ("ts-node", "ts-node"),
        ("tsx ", "tsx"),
        ("nodemon", "nodemon"),
        ("dotnet run", "dotnet run"),
        ("spring-boot", "spring boot"),
        ("http.server", "http.server"),
    ];
    let mut framework = None;
    for (needle, label) in markers {
        if lower_cmd.contains(needle) {
            framework = Some(label);
            break;
        }
    }

    let folder = folder_name_from_path(cwd)
        .or_else(|| folder_from_cmdline_path(cmdline))
        .or_else(|| {
            if !exe_path.is_empty() && !exe_path.to_ascii_lowercase().contains("\\windows\\") {
                folder_name_from_path(parent_dir(exe_path))
            } else {
                None
            }
        });

    match (folder, framework) {
        (Some(dir), Some(fw)) => format!("{dir} ({fw})"),
        (Some(dir), None) => dir,
        (None, Some(fw)) => fw.to_string(),
        (None, None) => {
            let trimmed = cmdline.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(process_name) {
                String::new()
            } else {
                // Shorten very long command lines for table display.
                let chars: Vec<char> = trimmed.chars().collect();
                if chars.len() > 64 {
                    chars[..61].iter().collect::<String>() + "…"
                } else {
                    trimmed.to_string()
                }
            }
        }
    }
}

fn parent_dir(path: &str) -> &str {
    let p = path.trim().trim_end_matches(['\\', '/']);
    match p.rfind(['\\', '/']) {
        Some(idx) if idx > 2 => &p[..idx],
        _ => "",
    }
}

fn folder_name_from_path(path: &str) -> Option<String> {
    let mut cleaned = path.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    loop {
        if cleaned.is_empty() {
            return None;
        }
        let name = cleaned.rsplit(['\\', '/']).next()?.trim();
        if name.is_empty() || name.ends_with(':') {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "system32" | "syswow64" | "windows" | "bin" | "debug" | "release" | "target" | "dist" | "build" | "out"
        ) {
            cleaned = parent_dir(cleaned);
            continue;
        }
        // Skip generic runtime installation folders (e.g. C:\Python312, C:\Program Files\nodejs).
        if lower == "nodejs"
            || lower == "dotnet"
            || lower == "program files"
            || lower == "program files (x86)"
            || lower.starts_with("python3")
            || lower.starts_with("jdk")
            || lower == "rustup"
        {
            return None;
        }
        return Some(name.to_string());
    }
}

fn folder_from_cmdline_path(cmdline: &str) -> Option<String> {
    // Look for a script path argument like `C:\projects\myapp\node_modules\.bin\vite.js`
    for token in cmdline.split_whitespace() {
        let t = token.trim_matches(['"', '\'']);
        if (t.contains('\\') || t.contains('/'))
            && (t.ends_with(".js")
                || t.ends_with(".ts")
                || t.ends_with(".mjs")
                || t.ends_with(".py")
                || t.ends_with(".dll"))
        {
            let lower = t.to_ascii_lowercase();
            if let Some(pos) = lower.find("node_modules") {
                let prefix = t[..pos].trim_end_matches(['\\', '/']);
                if let Some(name) = folder_name_from_path(prefix) {
                    return Some(name);
                }
            }
            if let Some(name) = folder_name_from_path(parent_dir(t)) {
                return Some(name);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_windows_system_processes() {
        assert!(is_system_process(0, "System Idle Process", ""));
        assert!(is_system_process(4, "System", ""));
        assert!(is_system_process(812, "svchost.exe", r"C:\Windows\System32\svchost.exe"));
        assert!(is_system_process(644, "lsass.exe", r"C:\Windows\System32\lsass.exe"));
        assert!(!is_system_process(1234, "node.exe", r"C:\Program Files\nodejs\node.exe"));
        assert!(!is_system_process(5678, "myapp.exe", r"C:\dev\myapp\target\debug\myapp.exe"));
    }

    #[test]
    fn classifies_dev_ports_vs_noise() {
        assert!(is_dev_port(
            5173,
            Protocol::Tcp,
            TcpState::Listen,
            4200,
            "node.exe",
            r"C:\Program Files\nodejs\node.exe",
            false
        ));
        assert!(!is_dev_port(
            135,
            Protocol::Tcp,
            TcpState::Listen,
            800,
            "svchost.exe",
            r"C:\Windows\System32\svchost.exe",
            true
        ));
        assert!(!is_dev_port(
            49665,
            Protocol::Tcp,
            TcpState::Listen,
            600,
            "lsass.exe",
            r"C:\Windows\System32\lsass.exe",
            true
        ));
        assert!(!is_dev_port(
            54321,
            Protocol::Tcp,
            TcpState::Established,
            9000,
            "chrome.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            false
        ));
        assert!(is_dev_port(
            8080,
            Protocol::Tcp,
            TcpState::Listen,
            9999,
            "my-api.exe",
            r"C:\dev\my-api\target\debug\my-api.exe",
            false
        ));
    }

    #[test]
    fn extracts_project_hint_from_cwd_and_cmdline() {
        let hint = project_hint(
            "node.exe",
            r#"node.exe C:\work\web-app\node_modules\.bin\vite --port 5173"#,
            r"C:\work\web-app",
            r"C:\Program Files\nodejs\node.exe",
        );
        assert_eq!(hint, "web-app (vite)");

        let hint2 = project_hint(
            "python.exe",
            "python -m uvicorn app.main:app --reload",
            "",
            r"C:\Python312\python.exe",
        );
        assert_eq!(hint2, "uvicorn");

        let hint3 = project_hint(
            "my-app.exe",
            r"C:\dev\awesome-api\target\debug\my-app.exe",
            "",
            r"C:\dev\awesome-api\target\debug\my-app.exe",
        );
        assert_eq!(hint3, "awesome-api");
    }

    #[test]
    fn known_port_labels() {
        assert_eq!(common_port_label(5173), Some("Vite"));
        assert_eq!(common_port_label(5432), Some("PostgreSQL"));
        assert_eq!(common_port_label(6379), Some("Redis"));
        assert_eq!(common_port_label(27017), Some("MongoDB"));
        assert_eq!(common_port_label(12345), None);
    }
}
