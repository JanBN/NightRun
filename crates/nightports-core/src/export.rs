//! Export port snapshots to CSV (RFC 4180) and pretty JSON.
use crate::model::PortEntry;
use std::path::Path;

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Format port entries as RFC 4180 CSV.
pub fn to_csv(entries: &[&PortEntry]) -> String {
    let mut out = String::from(
        "port,protocol,ip_version,state,local_addr,remote_addr,process_name,pid,cpu_percent,memory_mb,is_dev,is_system,is_elevated,port_label,project_hint,cwd,exe_path,cmdline\r\n",
    );
    for e in entries {
        let fields = [
            e.local_port.to_string(),
            e.protocol.as_str().to_string(),
            e.ip_version.as_str().to_string(),
            e.state.as_str().to_string(),
            e.local_addr.clone(),
            e.remote_display(),
            e.process_name.clone(),
            e.pid.to_string(),
            format!("{:.1}", e.cpu_percent),
            format!("{:.1}", e.memory_mb),
            e.is_dev.to_string(),
            e.is_system.to_string(),
            e.is_elevated.to_string(),
            e.port_label.clone(),
            e.project_hint.clone(),
            e.cwd.clone(),
            e.exe_path.clone(),
            e.cmdline.clone(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_escape(f)).collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}

/// Format port entries as pretty-printed JSON.
pub fn to_json(entries: &[&PortEntry]) -> Result<String, String> {
    serde_json::to_string_pretty(entries).map_err(|e| format!("JSON export failed: {e}"))
}

pub fn write_csv(path: &Path, entries: &[&PortEntry]) -> Result<(), String> {
    let data = to_csv(entries);
    std::fs::write(path, data).map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

pub fn write_json(path: &Path, entries: &[&PortEntry]) -> Result<(), String> {
    let data = to_json(entries)?;
    std::fs::write(path, data).map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IpVersion, Protocol, TcpState};

    fn sample_entry() -> PortEntry {
        PortEntry {
            protocol: Protocol::Tcp,
            ip_version: IpVersion::V4,
            local_addr: "127.0.0.1".into(),
            local_port: 5173,
            remote_addr: "0.0.0.0".into(),
            remote_port: 0,
            state: TcpState::Listen,
            pid: 4242,
            process_name: "node.exe".into(),
            exe_path: r"C:\Program Files\nodejs\node.exe".into(),
            cmdline: r#"node "vite, dev" --port 5173"#.into(),
            cwd: r"C:\dev\app".into(),
            project_hint: "app (vite)".into(),
            port_label: "Vite".into(),
            cpu_percent: 1.25,
            memory_mb: 128.4,
            is_system: false,
            is_elevated: false,
            is_dev: true,
            first_seen_ms: 0,
            is_new: false,
        }
    }

    #[test]
    fn csv_escapes_commas_and_quotes() {
        let e = sample_entry();
        let csv = to_csv(&[&e]);
        assert!(csv.starts_with("port,protocol,ip_version,state,"));
        assert!(csv.contains("5173,TCP,IPv4,LISTEN,127.0.0.1,*,node.exe,4242,1.2,128.4,true,false,false,Vite,app (vite)"));
        assert!(csv.contains("\"node \"\"vite, dev\"\" --port 5173\""));
    }

    #[test]
    fn json_export_is_valid_array() {
        let e = sample_entry();
        let json = to_json(&[&e]).expect("json export");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed.as_array().unwrap().len(), 1);
        assert_eq!(parsed[0]["local_port"], 5173);
        assert_eq!(parsed[0]["process_name"], "node.exe");
    }
}
