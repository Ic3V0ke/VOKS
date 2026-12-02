use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub trait DeviceConnection {
    fn probe(&self, transport_id: Option<u32>) -> Result<Value, String>;
}

pub struct AdbProbe {
    pub script: PathBuf,
    pub output_directory: PathBuf,
}

impl DeviceConnection for AdbProbe {
    fn probe(&self, transport_id: Option<u32>) -> Result<Value, String> {
        let system_root =
            std::env::var_os("SystemRoot").ok_or("Windows SystemRoot is unavailable.")?;
        let powershell =
            PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let mut command = Command::new(powershell);
        command
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&self.script)
            .arg("-OutputDirectory")
            .arg(&self.output_directory)
            .arg("-Json");
        if let Some(id) = transport_id {
            if id == 0 || id > i32::MAX as u32 {
                return Err("Invalid ADB transport ID.".into());
            }
            command.arg("-TransportId").arg(id.to_string());
        }
        let output = command.output().map_err(|error| error.to_string())?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "ADB probe failed: {}",
                detail.trim().chars().take(400).collect::<String>()
            ));
        }
        let data: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("Could not parse the ADB report: {error}"))?;
        if data["source"] != "adb" || data["schemaVersion"] != 1 {
            return Err("Unsupported ADB report version.".into());
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};

    #[test]
    fn windows_powershell_roundtrips_probe_json_and_writes_reports() {
        let timestamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let output_directory = std::env::temp_dir().join(format!("voks report {timestamp}"));
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/probe-device.ps1");
        let result = AdbProbe {
            script,
            output_directory: output_directory.clone(),
        }
        .probe(Some(i32::MAX as u32));

        let files = fs::read_dir(&output_directory)
            .ok()
            .into_iter()
            .flatten()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for file in &files {
            fs::remove_file(file.path()).unwrap();
        }
        if output_directory.is_dir() {
            fs::remove_dir(&output_directory).unwrap();
        }
        let report = result.expect("Windows PowerShell diagnostic");
        assert_eq!(files.len(), 2);
        assert_eq!(report["source"], "adb");
        assert!(report["device"].is_null());
        assert!(report["guidance"].is_array());
    }
}
