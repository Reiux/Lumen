//! User-level background watch service installer/uninstaller for Lumen CLI.

use std::ffi::OsStr;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::fs::{self, OpenOptions};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::Command;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};

pub const SYSTEMD_UNIT_NAME: &str = "lumen-watch.service";
pub const LAUNCHD_LABEL: &str = "com.reiux.lumen.watch";
pub const LAUNCHD_PLIST_NAME: &str = "com.reiux.lumen.watch.plist";
pub const WINDOWS_TASK_NAME: &str = "LumenWatch";

#[cfg(any(target_os = "linux", target_os = "macos"))]
static SERVICE_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Rejects empty strings and any ASCII/Unicode control characters (including `\n`, `\r`, `\0`, `\t`).
pub fn validate_no_control_chars(label: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        bail!("{} cannot be empty.", label);
    }
    if let Some(ch) = value.chars().find(|c| c.is_control()) {
        bail!(
            "{} contains disallowed control character (U+{:04X}).",
            label,
            ch as u32
        );
    }
    Ok(())
}

pub fn validate_path_str<'a>(label: &str, path: &'a Path) -> Result<&'a str> {
    let s = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("{} is not valid UTF-8.", label))?;
    validate_no_control_chars(label, s)?;
    if s.trim().is_empty() {
        bail!("{} cannot be empty.", label);
    }
    Ok(s)
}

const EMAIL_DISALLOWED_SHELL_CHARS: &[char] = &[
    '$', '`', '"', '\'', '%', '&', '|', ';', '(', ')', '<', '>',
];

const WINDOWS_CMD_PS_DISALLOWED_CHARS: &[char] = &[
    '"', '$', '`', '%', '&', '|', ';', '<', '>', '^', '!', '\'', '{', '}', '#',
];

fn is_unicode_smart_quote_or_line_sep(c: char) -> bool {
    matches!(c, '\u{2018}'..='\u{201F}' | '\u{2028}' | '\u{2029}')
}

pub fn validate_account_email(email: &str) -> Result<String> {
    validate_no_control_chars("Account email", email)?;
    let trimmed = email.trim();
    if trimmed.is_empty() {
        bail!("Account email cannot be empty.");
    }
    if trimmed.chars().any(|c| c.is_whitespace()) {
        bail!("Account email must not contain whitespace.");
    }
    if let Some(ch) = trimmed
        .chars()
        .find(|c| EMAIL_DISALLOWED_SHELL_CHARS.contains(c))
    {
        bail!("Account email contains disallowed shell metacharacter '{}'.", ch);
    }
    Ok(trimmed.to_string())
}

fn validate_windows_instruction_arg(label: &str, value: &str) -> Result<()> {
    validate_no_control_chars(label, value)?;
    if value.ends_with('\\') {
        bail!("{} must not end with a trailing backslash.", label);
    }
    if let Some(ch) = value.chars().find(|&c| {
        WINDOWS_CMD_PS_DISALLOWED_CHARS.contains(&c) || is_unicode_smart_quote_or_line_sep(c)
    }) {
        bail!(
            "{} contains disallowed Windows shell metacharacter '{}' (U+{:04X}).",
            label,
            ch,
            ch as u32
        );
    }
    Ok(())
}

fn build_watch_args(
    config_path: Option<&Path>,
    account: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    let cfg = match config_path {
        Some(p) => Some(validate_path_str("Config path", p)?.to_string()),
        None => None,
    };
    let acct = match account {
        Some(a) => Some(validate_account_email(a)?),
        None => None,
    };
    Ok((cfg, acct))
}

fn escape_systemd_quoted(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            '$' => out.push_str("$$"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn systemd_unit_path_from_env(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf> {
    let base = match xdg_config_home.filter(|v| !v.is_empty()) {
        Some(xdg) => PathBuf::from(xdg),
        None => {
            let h = home
                .filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("Neither XDG_CONFIG_HOME nor HOME is set."))?;
            PathBuf::from(h).join(".config")
        }
    };
    Ok(base.join("systemd").join("user").join(SYSTEMD_UNIT_NAME))
}

pub fn launchd_plist_path_from_home(home: Option<&OsStr>) -> Result<PathBuf> {
    let h = home
        .filter(|v| !v.is_empty())
        .ok_or_else(|| anyhow::anyhow!("HOME environment variable is not set."))?;
    Ok(PathBuf::from(h)
        .join("Library")
        .join("LaunchAgents")
        .join(LAUNCHD_PLIST_NAME))
}

pub fn launchd_log_dir_from_home(home: Option<&OsStr>) -> Result<PathBuf> {
    let h = home
        .filter(|v| !v.is_empty())
        .ok_or_else(|| anyhow::anyhow!("HOME environment variable is not set."))?;
    Ok(PathBuf::from(h)
        .join("Library")
        .join("Logs")
        .join("Lumen"))
}

pub fn render_systemd_unit(
    exe_path: &Path,
    config_path: Option<&Path>,
    account: Option<&str>,
) -> Result<String> {
    let exe_str = validate_path_str("Executable path", exe_path)?;
    let (cfg_opt, acct_opt) = build_watch_args(config_path, account)?;

    let mut exec_parts = vec![format!("\"{}\"", escape_systemd_quoted(exe_str))];
    if let Some(cfg) = cfg_opt {
        exec_parts.push("--config".to_string());
        exec_parts.push(format!("\"{}\"", escape_systemd_quoted(&cfg)));
    }
    exec_parts.push("watch".to_string());
    if let Some(acct) = acct_opt {
        exec_parts.push("--account".to_string());
        exec_parts.push(format!("\"{}\"", escape_systemd_quoted(&acct)));
    }

    Ok(format!(
        "[Unit]\n\
         Description=Lumen Google Photos Watch Service\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exec_parts.join(" ")
    ))
}

pub fn render_launchd_plist(
    exe_path: &Path,
    config_path: Option<&Path>,
    account: Option<&str>,
    log_dir: &Path,
) -> Result<String> {
    let exe_str = validate_path_str("Executable path", exe_path)?;
    let log_dir_str = validate_path_str("Log directory", log_dir)?;
    let (cfg_opt, acct_opt) = build_watch_args(config_path, account)?;

    let mut program_args = vec![exe_str.to_string()];
    if let Some(cfg) = cfg_opt {
        program_args.push("--config".to_string());
        program_args.push(cfg);
    }
    program_args.push("watch".to_string());
    if let Some(acct) = acct_opt {
        program_args.push("--account".to_string());
        program_args.push(acct);
    }

    let args_xml: String = program_args
        .iter()
        .map(|arg| format!("        <string>{}</string>\n", escape_xml(arg)))
        .collect();

    let stdout_log = Path::new(log_dir_str).join("lumen-watch.out.log");
    let stderr_log = Path::new(log_dir_str).join("lumen-watch.err.log");
    let stdout_str = validate_path_str("StandardOutPath", &stdout_log)?;
    let stderr_str = validate_path_str("StandardErrorPath", &stderr_log)?;

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>Label</key>\n\
             <string>{label}</string>\n\
             <key>ProgramArguments</key>\n\
             <array>\n\
         {args}\
             </array>\n\
             <key>RunAtLoad</key>\n\
             <true/>\n\
             <key>KeepAlive</key>\n\
             <true/>\n\
             <key>StandardOutPath</key>\n\
             <string>{stdout}</string>\n\
             <key>StandardErrorPath</key>\n\
             <string>{stderr}</string>\n\
         </dict>\n\
         </plist>\n",
        label = escape_xml(LAUNCHD_LABEL),
        args = args_xml,
        stdout = escape_xml(stdout_str),
        stderr = escape_xml(stderr_str),
    ))
}

fn escape_windows_schtasks_inner(raw: &str) -> String {
    let escaped = raw.replace('"', "\\\"");
    let trailing_backslashes = escaped.chars().rev().take_while(|&c| c == '\\').count();
    if trailing_backslashes > 0 {
        format!("{}{}", escaped, "\\".repeat(trailing_backslashes))
    } else {
        escaped
    }
}

fn format_powershell_single_quoted(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "''"))
}

pub fn render_windows_install_instructions(
    exe_path: &Path,
    config_path: Option<&Path>,
    account: Option<&str>,
) -> Result<String> {
    let exe_str = validate_path_str("Executable path", exe_path)?;
    validate_windows_instruction_arg("Executable path", exe_str)?;
    let (cfg_opt, acct_opt) = build_watch_args(config_path, account)?;
    if let Some(ref cfg) = cfg_opt {
        validate_windows_instruction_arg("Config path", cfg)?;
    }
    if let Some(ref acct) = acct_opt {
        validate_windows_instruction_arg("Account email", acct)?;
    }

    let mut gui_args = Vec::new();
    if let Some(ref cfg) = cfg_opt {
        gui_args.push(format!("--config \"{}\"", cfg));
    }
    gui_args.push("watch".to_string());
    if let Some(ref acct) = acct_opt {
        gui_args.push(format!("--account \"{}\"", acct));
    }

    let ps_tr_raw = format!("\"{}\" {}", exe_str, gui_args.join(" "));
    let ps_tr = format_powershell_single_quoted(&ps_tr_raw);

    let mut cmd_args = Vec::new();
    if let Some(ref cfg) = cfg_opt {
        cmd_args.push(format!("--config \\\"{}\\\"", escape_windows_schtasks_inner(cfg)));
    }
    cmd_args.push("watch".to_string());
    if let Some(ref acct) = acct_opt {
        cmd_args.push(format!("--account \\\"{}\\\"", escape_windows_schtasks_inner(acct)));
    }

    let cmd_tr_value = format!(
        "\\\"{}\\\" {}",
        escape_windows_schtasks_inner(exe_str),
        cmd_args.join(" ")
    );

    Ok(format!(
        "Windows Task Scheduler Setup Instructions (no system changes were made):\n\
         \n\
         Option 1 — PowerShell (schtasks):\n\
           $tr = {ps_tr}\n\
           if ($PSVersionTable.PSVersion -lt [version]'7.3') {{ $tr = $tr.Replace('\"', '\\\"') }}\n\
           & schtasks.exe /Create /TN '{task}' /TR $tr /SC ONLOGON /RL LIMITED /F\n\
           & schtasks.exe /Run /TN '{task}'\n\
         \n\
         Option 2 — Command Prompt (cmd.exe):\n\
           schtasks /Create /TN \"{task}\" /TR \"{cmd_tr}\" /SC ONLOGON /RL LIMITED /F\n\
           schtasks /Run /TN \"{task}\"\n\
         \n\
         Option 3 — Task Scheduler GUI (taskschd.msc):\n\
           1. Open Task Scheduler (Win+R -> taskschd.msc) -> Create Task...\n\
           2. Name: {task}\n\
           3. Triggers -> New -> Begin the task: At log on (current user)\n\
           4. Actions -> New -> Start a program:\n\
              Program/script: {exe}\n\
              Add arguments:  {gui_args}\n\
           5. Settings -> Uncheck \"Stop the task if it runs longer than\" and enable \"If the task fails, restart every 1 minute\"\n",
        task = WINDOWS_TASK_NAME,
        ps_tr = ps_tr,
        cmd_tr = cmd_tr_value,
        exe = exe_str,
        gui_args = gui_args.join(" "),
    ))
}

pub fn render_windows_uninstall_instructions() -> String {
    format!(
        "Windows Task Scheduler Uninstall Instructions (no system changes were made):\n\
         \n\
         Option 1 — PowerShell / Command Prompt (schtasks):\n\
           schtasks /End /TN \"{task}\"\n\
           schtasks /Delete /TN \"{task}\" /F\n\
         \n\
         Option 2 — Task Scheduler GUI (taskschd.msc):\n\
           1. Open Task Scheduler (Win+R -> taskschd.msc)\n\
           2. Locate \"{task}\" in Task Scheduler Library -> End -> Delete\n",
        task = WINDOWS_TASK_NAME,
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn write_file_atomic(path: &Path, content: &str, unix_mode: u32) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            bail!("Refusing to overwrite symlink at {}", path.display());
        }
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Invalid target path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create directory {}", parent.display()))?;

    let seq = SERVICE_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("service");
    let tmp_path = path.with_file_name(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(unix_mode);
        }
        #[cfg(not(unix))]
        let _ = unix_mode;

        let mut f = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(unix_mode));
        }
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e).with_context(|| format!("Failed to write temporary file {}", tmp_path.display()));
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e).with_context(|| format!("Failed to install service file at {}", path.display()));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(unix_mode));
    }

    Ok(())
}

pub fn handle_service_install(
    config_path_override: Option<&Path>,
    account: Option<&str>,
) -> Result<()> {
    let exe_path = std::env::current_exe().context("Failed to resolve current executable path")?;

    #[cfg(target_os = "linux")]
    {
        let unit_content = render_systemd_unit(&exe_path, config_path_override, account)?;
        let unit_path = systemd_unit_path_from_env(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )?;
        write_file_atomic(&unit_path, &unit_content, 0o644)?;
        println!("Wrote systemd user unit to: {}", unit_path.display());

        let reload = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        match reload {
            Ok(out) if out.status.success() => {
                let enable = Command::new("systemctl")
                    .args(["--user", "enable", "--now", SYSTEMD_UNIT_NAME])
                    .output();
                match enable {
                    Ok(en_out) if en_out.status.success() => {
                        println!("Enabled and started {} via systemctl --user.", SYSTEMD_UNIT_NAME);
                    }
                    Ok(en_out) => {
                        let stderr = String::from_utf8_lossy(&en_out.stderr);
                        eprintln!(
                            "Warning: `systemctl --user enable --now {}` failed ({}).",
                            SYSTEMD_UNIT_NAME,
                            stderr.trim()
                        );
                        println!(
                            "Run manually when a user systemd session is active:\n  systemctl --user daemon-reload\n  systemctl --user enable --now {}",
                            SYSTEMD_UNIT_NAME
                        );
                    }
                    Err(e) => {
                        eprintln!("Warning: unable to run systemctl ({}).", e);
                        println!(
                            "Run manually:\n  systemctl --user daemon-reload\n  systemctl --user enable --now {}",
                            SYSTEMD_UNIT_NAME
                        );
                    }
                }
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                eprintln!(
                    "Warning: `systemctl --user daemon-reload` did not succeed ({}).",
                    stderr.trim()
                );
                println!(
                    "Unit file saved at {}. To enable manually:\n  systemctl --user daemon-reload\n  systemctl --user enable --now {}",
                    unit_path.display(),
                    SYSTEMD_UNIT_NAME
                );
            }
            Err(e) => {
                eprintln!("Warning: systemctl is unavailable ({}).", e);
                println!(
                    "Unit file saved at {}. To enable manually:\n  systemctl --user daemon-reload\n  systemctl --user enable --now {}",
                    unit_path.display(),
                    SYSTEMD_UNIT_NAME
                );
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME");
        let plist_path = launchd_plist_path_from_home(home.as_deref())?;
        let log_dir = launchd_log_dir_from_home(home.as_deref())?;
        fs::create_dir_all(&log_dir)
            .with_context(|| format!("Failed to create log directory {}", log_dir.display()))?;

        let plist_content = render_launchd_plist(&exe_path, config_path_override, account, &log_dir)?;
        write_file_atomic(&plist_path, &plist_content, 0o644)?;
        println!("Wrote LaunchAgent plist to: {}", plist_path.display());

        let _ = Command::new("launchctl")
            .arg("unload")
            .arg("-w")
            .arg(&plist_path)
            .output();

        match Command::new("launchctl")
            .arg("load")
            .arg("-w")
            .arg(&plist_path)
            .output()
        {
            Ok(out) if out.status.success() => {
                println!("Loaded LaunchAgent {} via launchctl.", LAUNCHD_LABEL);
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                eprintln!("Warning: `launchctl load -w` failed ({}).", stderr.trim());
                println!("Run manually:\n  launchctl load -w \"{}\"", plist_path.display());
            }
            Err(e) => {
                eprintln!("Warning: launchctl unavailable ({}).", e);
                println!("Run manually:\n  launchctl load -w \"{}\"", plist_path.display());
            }
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let instructions = render_windows_install_instructions(&exe_path, config_path_override, account)?;
        print!("{}", instructions);
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (exe_path, config_path_override, account);
        bail!("Service installation is not supported on this operating system.");
    }
}

pub fn handle_service_uninstall() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let unit_path = systemd_unit_path_from_env(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )?;

        match Command::new("systemctl")
            .args(["--user", "disable", "--now", SYSTEMD_UNIT_NAME])
            .output()
        {
            Ok(out) if !out.status.success() => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stderr.trim().is_empty() {
                    eprintln!("Note: systemctl disable returned: {}", stderr.trim());
                }
            }
            Err(e) => {
                eprintln!("Note: systemctl unavailable ({}); removing unit file directly.", e);
            }
            _ => {}
        }

        if let Ok(meta) = fs::symlink_metadata(&unit_path) {
            if meta.file_type().is_symlink() {
                bail!("Refusing to remove symlink at {}", unit_path.display());
            }
            fs::remove_file(&unit_path)
                .with_context(|| format!("Failed to remove unit file {}", unit_path.display()))?;
            println!("Removed systemd user unit: {}", unit_path.display());
        } else {
            println!("No systemd user unit found at: {}", unit_path.display());
        }

        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();

        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let plist_path = launchd_plist_path_from_home(std::env::var_os("HOME").as_deref())?;
        match Command::new("launchctl")
            .arg("unload")
            .arg("-w")
            .arg(&plist_path)
            .output()
        {
            Ok(out) if !out.status.success() => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stderr.trim().is_empty() {
                    eprintln!("Note: launchctl unload returned: {}", stderr.trim());
                }
            }
            Err(e) => {
                eprintln!("Note: launchctl unavailable ({}); removing plist directly.", e);
            }
            _ => {}
        }

        if let Ok(meta) = fs::symlink_metadata(&plist_path) {
            if meta.file_type().is_symlink() {
                bail!("Refusing to remove symlink at {}", plist_path.display());
            }
            fs::remove_file(&plist_path)
                .with_context(|| format!("Failed to remove plist {}", plist_path.display()))?;
            println!("Removed LaunchAgent plist: {}", plist_path.display());
        } else {
            println!("No LaunchAgent plist found at: {}", plist_path.display());
        }

        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        print!("{}", render_windows_uninstall_instructions());
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        bail!("Service uninstallation is not supported on this operating system.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn test_systemd_unit_rendering_and_escaping() {
        let unit = render_systemd_unit(
            Path::new("/usr/local/bin/lumen-cli"),
            Some(Path::new("/etc/lumen/lumen.config")),
            Some("alice@example.com"),
        )
        .unwrap();

        assert!(unit.contains("[Unit]"));
        assert!(unit.contains("[Service]"));
        assert!(unit.contains("ExecStart=\"/usr/local/bin/lumen-cli\" --config \"/etc/lumen/lumen.config\" watch --account \"alice@example.com\""));
        assert!(unit.contains("Restart=on-failure"));
        assert!(unit.contains("RestartSec=10"));
        assert!(unit.contains("[Install]"));
        assert!(unit.contains("WantedBy=default.target"));

        // Special characters in paths (spaces, quotes, %, $) must be escaped inside quotes
        let tricky = render_systemd_unit(
            Path::new("/opt/My Apps/100%$lumen\"cli"),
            None,
            None,
        )
        .unwrap();
        assert!(tricky.contains("ExecStart=\"/opt/My Apps/100%%$$lumen\\\"cli\" watch\n"));
    }

    #[test]
    fn test_systemd_unit_path_xdg_and_home_fallback() {
        let xdg = OsString::from("/custom/xdg");
        let home = OsString::from("/home/alice");

        let with_xdg = systemd_unit_path_from_env(Some(&xdg), Some(&home)).unwrap();
        assert_eq!(
            with_xdg,
            PathBuf::from("/custom/xdg/systemd/user/lumen-watch.service")
        );

        let fallback = systemd_unit_path_from_env(None, Some(&home)).unwrap();
        assert_eq!(
            fallback,
            PathBuf::from("/home/alice/.config/systemd/user/lumen-watch.service")
        );

        let empty_xdg = OsString::from("");
        let fallback_empty = systemd_unit_path_from_env(Some(&empty_xdg), Some(&home)).unwrap();
        assert_eq!(
            fallback_empty,
            PathBuf::from("/home/alice/.config/systemd/user/lumen-watch.service")
        );

        assert!(systemd_unit_path_from_env(None, None).is_err());
    }

    #[test]
    fn test_launchd_plist_rendering_and_xml_escaping() {
        let plist = render_launchd_plist(
            Path::new("/Applications/Lumen & Watch/lumen-cli"),
            Some(Path::new("/Users/alice/Library/Application Support/lumen<'1>.config")),
            Some("alice+tag1@example.com"),
            Path::new("/Users/alice/Library/Logs/Lumen"),
        )
        .unwrap();

        assert!(plist.contains("<key>Label</key>"));
        assert!(plist.contains("<string>com.reiux.lumen.watch</string>"));
        assert!(plist.contains("<key>ProgramArguments</key>"));
        assert!(plist.contains("<string>/Applications/Lumen &amp; Watch/lumen-cli</string>"));
        assert!(plist.contains("<string>/Users/alice/Library/Application Support/lumen&lt;&apos;1&gt;.config</string>"));
        assert!(plist.contains("<string>alice+tag1@example.com</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        assert!(plist.contains("<key>KeepAlive</key>"));
        assert!(plist.contains("<key>StandardOutPath</key>"));
        assert!(plist.contains("<string>/Users/alice/Library/Logs/Lumen/lumen-watch.out.log</string>"));
        assert!(plist.contains("<key>StandardErrorPath</key>"));
        assert!(plist.contains("<string>/Users/alice/Library/Logs/Lumen/lumen-watch.err.log</string>"));
        // Verify raw unescaped XML chars never slip in
        assert!(!plist.contains("Lumen & Watch"));
        assert!(!plist.contains("lumen<1>"));
    }

    #[test]
    fn test_launchd_path_helpers() {
        let home = OsString::from("/Users/alice");
        assert_eq!(
            launchd_plist_path_from_home(Some(&home)).unwrap(),
            PathBuf::from("/Users/alice/Library/LaunchAgents/com.reiux.lumen.watch.plist")
        );
        assert_eq!(
            launchd_log_dir_from_home(Some(&home)).unwrap(),
            PathBuf::from("/Users/alice/Library/Logs/Lumen")
        );
        assert!(launchd_plist_path_from_home(None).is_err());
    }

    #[test]
    fn test_service_renderers_reject_control_chars_and_newlines() {
        let bad_inputs = [
            "alice@example.com\nExecStart=/bin/sh",
            "alice@example.com\r",
            "alice@example.com\0evil",
            "alice@example.com\t",
            "alice bob@example.com",
            "   ",
        ];

        for bad in bad_inputs {
            assert!(
                render_systemd_unit(Path::new("/usr/bin/lumen-cli"), None, Some(bad)).is_err(),
                "systemd must reject bad account {:?}",
                bad
            );
            assert!(
                render_launchd_plist(
                    Path::new("/usr/bin/lumen-cli"),
                    None,
                    Some(bad),
                    Path::new("/Users/alice/Library/Logs/Lumen")
                )
                .is_err(),
                "launchd must reject bad account {:?}",
                bad
            );
            assert!(
                render_windows_install_instructions(
                    Path::new("C:\\Program Files\\Lumen\\lumen-cli.exe"),
                    None,
                    Some(bad)
                )
                .is_err(),
                "windows must reject bad account {:?}",
                bad
            );
        }

        // Control chars / newlines in exe path and config path must also be rejected
        for bad_path in [
            "/usr/bin/lumen-cli\nExecStart=/bin/sh",
            "/usr/bin/lumen\rcli",
            "/usr/bin/lumen\0cli",
        ] {
            assert!(render_systemd_unit(Path::new(bad_path), None, None).is_err());
            assert!(
                render_systemd_unit(Path::new("/usr/bin/lumen-cli"), Some(Path::new(bad_path)), None)
                    .is_err()
            );
            assert!(render_launchd_plist(
                Path::new(bad_path),
                None,
                None,
                Path::new("/Users/alice/Library/Logs/Lumen")
            )
            .is_err());
            assert!(render_launchd_plist(
                Path::new("/usr/bin/lumen-cli"),
                Some(Path::new(bad_path)),
                None,
                Path::new("/Users/alice/Library/Logs/Lumen")
            )
            .is_err());
            assert!(render_windows_install_instructions(Path::new(bad_path), None, None).is_err());
            assert!(render_windows_install_instructions(
                Path::new("C:\\Lumen\\lumen-cli.exe"),
                Some(Path::new(bad_path)),
                None
            )
            .is_err());
        }
    }

    #[test]
    fn test_windows_guidance_output() {
        let install_txt = render_windows_install_instructions(
            Path::new("C:\\Program Files\\Lumen\\lumen-cli.exe"),
            Some(Path::new("C:\\Users\\Alice\\AppData\\Roaming\\lumen\\lumen.config")),
            Some("alice@example.com"),
        )
        .unwrap();

        assert!(install_txt.contains("schtasks /Create /TN \"LumenWatch\""));
        assert!(install_txt.contains("C:\\Program Files\\Lumen\\lumen-cli.exe"));
        assert!(install_txt.contains("--account"));
        assert!(install_txt.contains("alice@example.com"));
        assert!(install_txt.contains("Task Scheduler GUI (taskschd.msc)"));
        assert!(install_txt.contains("no system changes were made"));

        let uninstall_txt = render_windows_uninstall_instructions();
        assert!(uninstall_txt.contains("schtasks /End /TN \"LumenWatch\""));
        assert!(uninstall_txt.contains("schtasks /Delete /TN \"LumenWatch\" /F"));
        assert!(uninstall_txt.contains("no system changes were made"));

        // Program Files (x86) paths must remain valid
        assert!(render_windows_install_instructions(
            Path::new("C:\\Program Files (x86)\\Lumen\\lumen-cli.exe"),
            None,
            Some("alice@example.com"),
        )
        .is_ok());
    }

    #[test]
    fn test_email_and_windows_shell_metacharacters_rejected() {
        for bad_email in [
            "alice$x@example.com",
            "alice`id`@example.com",
            "alice\"@example.com",
            "alice'1@example.com",
            "alice%PATH%@example.com",
            "alice&calc@example.com",
            "alice|calc@example.com",
            "alice;calc@example.com",
            "alice(1)@example.com",
            "alice<1>@example.com",
        ] {
            assert!(
                validate_account_email(bad_email).is_err(),
                "expected validate_account_email to reject {:?}",
                bad_email
            );
        }

        for bad_win_path in [
            "C:\\Program Files\\Lumen\\",
            "C:\\Users\\Alice\\lumen\".exe",
            "C:\\Users\\Alice\\$env.exe",
            "C:\\Users\\Alice\\`calc.exe",
            "C:\\Users\\Alice\\%TEMP%\\lumen.exe",
            "C:\\Users\\Alice\\a&calc.exe",
            "C:\\Users\\Alice\\a|calc.exe",
            "C:\\Users\\Alice\\a;calc.exe",
            "C:\\Users\\Alice\\a>out.exe",
            "C:\\Users\\Alice\\a^b.exe",
            "C:\\Users\\Alice\\a!VAR!.exe",
        ] {
            assert!(
                render_windows_install_instructions(Path::new(bad_win_path), None, None).is_err(),
                "expected render_windows_install_instructions to reject {:?}",
                bad_win_path
            );
        }
    }

    #[test]
    fn test_windows_install_splits_powershell_and_cmd_and_neutralizes_parens() {
        let exe = Path::new("C:\\Program Files (x86)\\Lumen\\lumen-cli.exe");
        let cfg = Path::new("C:\\a (Start-Process calc) b\\lumen.config");
        let txt = render_windows_install_instructions(exe, Some(cfg), Some("alice@example.com"))
            .expect("paths with parentheses must render safely");

        assert!(txt.contains("Option 1 — PowerShell"), "missing PowerShell section:\n{txt}");
        assert!(txt.contains("Option 2 — Command Prompt (cmd.exe)"), "missing cmd.exe section:\n{txt}");
        assert!(txt.contains("Option 3 — Task Scheduler GUI (taskschd.msc)"), "missing GUI section:\n{txt}");

        let ps_start = txt.find("Option 1 — PowerShell").unwrap();
        let cmd_start = txt.find("Option 2 — Command Prompt (cmd.exe)").unwrap();
        let gui_start = txt.find("Option 3 — Task Scheduler GUI").unwrap();
        let ps_section = &txt[ps_start..cmd_start];
        let cmd_section = &txt[cmd_start..gui_start];

        // PowerShell must define $tr as a single-quoted literal and invoke & schtasks.exe with $tr.
        let tr_line = ps_section
            .lines()
            .find(|l| l.trim_start().starts_with("$tr = '"))
            .expect("PowerShell section must assign $tr with a single-quoted literal");
        let tr_trimmed = tr_line.trim();
        assert!(
            tr_trimmed.ends_with('\''),
            "$tr line must close with single quote: {tr_trimmed}"
        );
        let tr_inner = tr_trimmed
            .strip_prefix("$tr = '")
            .unwrap()
            .strip_suffix('\'')
            .unwrap();
        assert!(
            !tr_inner.contains("\\\""),
            "PowerShell single-quoted $tr literal must not use backslash quote escaping: {tr_inner}"
        );
        assert!(tr_inner.contains("C:\\Program Files (x86)\\Lumen\\lumen-cli.exe"));
        assert!(tr_inner.contains("C:\\a (Start-Process calc) b\\lumen.config"));
        assert!(tr_inner.contains("alice@example.com"));
        // Verify no unescaped single quote appears inside the single-quoted literal.
        let without_doubled = tr_inner.replace("''", "");
        assert!(
            !without_doubled.contains('\''),
            "unescaped single quote inside PowerShell $tr literal: {tr_inner}"
        );
        assert!(
            ps_section.contains("& schtasks.exe /Create /TN 'LumenWatch' /TR $tr /SC ONLOGON /RL LIMITED /F"),
            "PowerShell section must call & schtasks.exe with /TR $tr:\n{ps_section}"
        );
        let create_line = ps_section
            .lines()
            .find(|l| l.contains("& schtasks.exe /Create"))
            .unwrap();
        assert!(
            !create_line.contains('(') && !create_line.contains(')'),
            "PowerShell schtasks invocation line must contain no parentheses: {create_line}"
        );

        // cmd.exe section keeps \" inner quoting inside outer double quotes.
        assert!(
            cmd_section.contains(
                "schtasks /Create /TN \"LumenWatch\" /TR \"\\\"C:\\Program Files (x86)\\Lumen\\lumen-cli.exe\\\" --config \\\"C:\\a (Start-Process calc) b\\lumen.config\\\" watch --account \\\"alice@example.com\\\"\""
            ),
            "unexpected cmd.exe command:\n{cmd_section}"
        );
    }

    #[test]
    fn test_windows_rejects_unicode_smart_quotes_and_ps_braces_hash() {
        let payloads = [
            "C:\\Users\\a\u{2018}b\\lumen.config",
            "C:\\Users\\a\u{2019}b\\lumen.config",
            "C:\\Users\\a\u{201A}b\\lumen.config",
            "C:\\Users\\a\u{201B}b\\lumen.config",
            "C:\\Users\\a\u{201C}b\\lumen.config",
            "C:\\Users\\a\u{201D}b\\lumen.config",
            "C:\\Users\\a\u{201E}b\\lumen.config",
            "C:\\Users\\a\u{201F}b\\lumen.config",
            "C:\\Users\\a\u{2028}b\\lumen.config",
            "C:\\Users\\a\u{2029}b\\lumen.config",
            "C:\\Users\\{calc}\\lumen.config",
            "C:\\Users\\a#comment\\lumen.config",
            "C:\\Users\\a\nb\\lumen.config",
            "C:\\Users\\a\rb\\lumen.config",
            "C:\\Users\\a\0b\\lumen.config",
        ];

        for bad in payloads {
            assert!(
                render_windows_install_instructions(Path::new(bad), None, None).is_err(),
                "expected exe_path rejection for {:?}",
                bad
            );
            assert!(
                render_windows_install_instructions(
                    Path::new("C:\\Program Files\\Lumen\\lumen-cli.exe"),
                    Some(Path::new(bad)),
                    None
                )
                .is_err(),
                "expected config_path rejection for {:?}",
                bad
            );
        }
    }

    #[test]
    fn test_powershell_single_quoted_doubles_apostrophe() {
        assert_eq!(
            format_powershell_single_quoted("\"C:\\Users\\O'Brien\\lumen-cli.exe\" watch"),
            "'\"C:\\Users\\O''Brien\\lumen-cli.exe\" watch'"
        );
    }
}
