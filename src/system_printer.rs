use std::{
    io::Write,
    process::{Command, Stdio},
};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

use thiserror::Error;

use crate::config::AgentConfig;

#[derive(Debug, Error)]
pub enum SystemPrinterError {
    #[error("No system printer found. Install or select a default printer in the OS.")]
    NotFound,

    #[error("Failed to start print command: {0}")]
    Command(#[from] std::io::Error),

    #[error("Print command failed: {0}")]
    CommandFailed(String),
}

#[derive(Clone)]
pub struct SystemPrinterManager {
    config: AgentConfig,
}

impl SystemPrinterManager {
    pub fn new(config: AgentConfig) -> Self {
        Self { config }
    }

    pub fn list(&self) -> Vec<String> {
        list_system_printers().unwrap_or_default()
    }

    pub fn print(&self, data: &[u8]) -> Result<(), SystemPrinterError> {
        print_with_system_backend(data, self.config.printer.system_printer_name.as_deref())
    }

    /// Sends the job to that queue and no other.
    pub fn print_to(&self, printer_name: &str, data: &[u8]) -> Result<(), SystemPrinterError> {
        print_with_system_backend(data, Some(printer_name))
    }
}

fn is_virtual_printer_name(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    [
        "microsoft print to pdf",
        "microsoft xps document writer",
        "fax",
        "onenote",
        "send to onenote",
    ]
    .iter()
    .any(|virtual_name| normalized.contains(virtual_name))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn list_system_printers() -> Result<Vec<String>, SystemPrinterError> {
    let output = Command::new("lpstat").arg("-p").output()?;
    if !output.status.success() {
        return Err(SystemPrinterError::CommandFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }

    let printers = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("printer ")?;
            Some(rest.split_whitespace().next()?.to_string())
        })
        .filter(|name| !is_virtual_printer_name(name))
        .collect::<Vec<_>>();

    if printers.is_empty() {
        return Err(SystemPrinterError::NotFound);
    }

    Ok(printers)
}

#[cfg(target_os = "windows")]
fn list_system_printers() -> Result<Vec<String>, SystemPrinterError> {
    let script = "Get-Printer | Select-Object -ExpandProperty Name";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output()?;

    if !output.status.success() {
        return Err(SystemPrinterError::CommandFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }

    let printers = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !is_virtual_printer_name(line))
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();

    if printers.is_empty() {
        return Err(SystemPrinterError::NotFound);
    }

    Ok(printers)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn list_system_printers() -> Result<Vec<String>, SystemPrinterError> {
    Err(SystemPrinterError::CommandFailed(
        "unsupported print backend on this platform".into(),
    ))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn print_with_system_backend(
    data: &[u8],
    printer_name: Option<&str>,
) -> Result<(), SystemPrinterError> {
    let mut cmd = Command::new("lp");
    cmd.arg("-o").arg("raw");

    if let Some(printer_name) = printer_name {
        cmd.arg("-d").arg(printer_name);
    }

    let mut child = cmd.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn()?;

    if let Some(stdin) = child.stdin.as_mut() {
        stdin.write_all(data)?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(SystemPrinterError::CommandFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }

    Ok(())
}

/// The script is a constant: the printer name and the job reach it through environment
/// variables and a file, never as script text. Printer names come from `PUT /config`, and
/// PowerShell has more quote characters than `'`.
#[cfg(target_os = "windows")]
const RAW_PRINT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$printerName = $env:NHA_PRINTER
if ([string]::IsNullOrWhiteSpace($printerName)) {
  $printerName = (Get-CimInstance Win32_Printer | Where-Object Default | Select-Object -First 1 -ExpandProperty Name)
}
if ([string]::IsNullOrWhiteSpace($printerName)) { throw 'No default printer configured' }
$code = @"
using System;
using System.Runtime.InteropServices;
public static class RawPrinterHelper {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
  public class DOCINFO {
    [MarshalAs(UnmanagedType.LPWStr)] public string pDocName;
    [MarshalAs(UnmanagedType.LPWStr)] public string pOutputFile;
    [MarshalAs(UnmanagedType.LPWStr)] public string pDataType;
  }
  [DllImport("winspool.drv", EntryPoint="OpenPrinterW", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool OpenPrinter(string pPrinterName, out IntPtr hPrinter, IntPtr pDefault);
  [DllImport("winspool.drv", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool ClosePrinter(IntPtr hPrinter);
  [DllImport("winspool.drv", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool StartDocPrinter(IntPtr hPrinter, int level, DOCINFO di);
  [DllImport("winspool.drv", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool EndDocPrinter(IntPtr hPrinter);
  [DllImport("winspool.drv", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool StartPagePrinter(IntPtr hPrinter);
  [DllImport("winspool.drv", SetLastError=true, CharSet=CharSet.Unicode)]
  public static extern bool EndPagePrinter(IntPtr hPrinter);
  [DllImport("winspool.drv", SetLastError=true)]
  public static extern bool WritePrinter(IntPtr hPrinter, byte[] pBytes, int dwCount, out int dwWritten);
}
"@
Add-Type -TypeDefinition $code
$bytes = [System.IO.File]::ReadAllBytes($env:NHA_JOB_FILE)
$doc = New-Object RawPrinterHelper+DOCINFO
$doc.pDocName = 'nubit-hardware-agent'
$doc.pDataType = 'RAW'
$handle = [IntPtr]::Zero
if (-not [RawPrinterHelper]::OpenPrinter($printerName, [ref]$handle, [IntPtr]::Zero)) { throw 'OpenPrinter failed' }
try {
  if (-not [RawPrinterHelper]::StartDocPrinter($handle, 1, $doc)) { throw 'StartDocPrinter failed' }
  try {
    if (-not [RawPrinterHelper]::StartPagePrinter($handle)) { throw 'StartPagePrinter failed' }
    try {
      $written = 0
      if (-not [RawPrinterHelper]::WritePrinter($handle, $bytes, $bytes.Length, [ref]$written)) { throw 'WritePrinter failed' }
      if ($written -ne $bytes.Length) { throw "Partial write: $written / $($bytes.Length)" }
    } finally { [void][RawPrinterHelper]::EndPagePrinter($handle) }
  } finally { [void][RawPrinterHelper]::EndDocPrinter($handle) }
} finally { [void][RawPrinterHelper]::ClosePrinter($handle) }
"#;

#[cfg(target_os = "windows")]
fn print_with_system_backend(
    data: &[u8],
    printer_name: Option<&str>,
) -> Result<(), SystemPrinterError> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static JOB_COUNTER: AtomicU32 = AtomicU32::new(0);

    // The job goes through a file: a command line holds 32 767 characters at most.
    let job_file = std::env::temp_dir().join(format!(
        "nubit-hardware-agent-{}-{}.job",
        std::process::id(),
        JOB_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&job_file)?
        .write_all(data)?;

    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            RAW_PRINT_SCRIPT,
        ])
        .env("NHA_PRINTER", printer_name.unwrap_or(""))
        .env("NHA_JOB_FILE", &job_file)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output();
    let _ = std::fs::remove_file(&job_file);
    let output = output?;

    if !output.status.success() {
        return Err(SystemPrinterError::CommandFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }

    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn print_with_system_backend(
    _data: &[u8],
    _printer_name: Option<&str>,
) -> Result<(), SystemPrinterError> {
    Err(SystemPrinterError::CommandFailed(
        "unsupported print backend on this platform".into(),
    ))
}
