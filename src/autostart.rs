use std::os::windows::process::CommandExt;
use std::process::Command;

use crate::{logger, util};

const TASK_NAME: &str = "TTS Dictation";
const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "TTS";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn apply_priority(high: bool) {
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        };
        let _ = SetPriorityClass(
            GetCurrentProcess(),
            if high {
                HIGH_PRIORITY_CLASS
            } else {
                NORMAL_PRIORITY_CLASS
            },
        );
    }
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if enabled {
        register()
    } else {
        unregister()
    }
}

fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn run(cmd: &str, args: &[&str]) -> Result<bool, String> {
    let out = Command::new(cmd)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    Ok(out.status.success())
}

fn register() -> Result<(), String> {
    let exe = exe_path();
    if exe.is_empty() {
        return Err("current exe path unknown".into());
    }
    let elevated = util::process_elevated(util::current_pid()).unwrap_or(false);
    if elevated {
        let xml = task_xml(&exe);
        util::ensure_dirs();
        let path = util::data_dir().join("task.xml");
        std::fs::write(&path, xml).map_err(|e| e.to_string())?;
        let xml_s = path.to_string_lossy().to_string();
        match run("schtasks", &["/Create", "/TN", TASK_NAME, "/XML", &xml_s, "/F"]) {
            Ok(true) => {
                logger::info("autostart task registered");
                let _ = run(
                    "reg",
                    &["delete", RUN_KEY, "/v", RUN_VALUE, "/f"],
                );
                return Ok(());
            }
            Ok(false) => logger::warn("schtasks create failed, fallback to HKCU Run"),
            Err(e) => logger::warn(&format!("schtasks error: {e}")),
        }
    }
    let value = format!("\"{exe}\" --autostart");
    match run(
        "reg",
        &[
            "add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &value, "/f",
        ],
    ) {
        Ok(true) => {
            logger::info("autostart registry fallback registered");
            Ok(())
        }
        Ok(false) => Err("reg add failed".into()),
        Err(e) => Err(e),
    }
}

fn unregister() -> Result<(), String> {
    let _ = run("schtasks", &["/Delete", "/TN", TASK_NAME, "/F"]);
    let _ = run("reg", &["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]);
    logger::info("autostart removed");
    Ok(())
}

fn task_xml(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>TTS Dictation</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <Delay>PT3S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>--autostart</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}
