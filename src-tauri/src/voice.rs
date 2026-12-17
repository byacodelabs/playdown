//! Voice input: the frontend records the microphone and sends a WAV; this
//! turns it into text with whisper.cpp's `whisper-cli`, which the user
//! installs (`brew install whisper.cpp`), the way PRs use `gh`.
//!
//! Nothing runs between recordings: one `whisper-cli` per clip, killed and
//! reaped if it overruns (proc::run). The audio goes to a private temp file
//! (whisper-cli 1.9.6 reads stdin but prints nothing for it) that is removed
//! on every path. Models are only taken from ~/.playdown/models.
//!
//! Setup is two buttons in Settings, run only when clicked: "Install" runs
//! `brew install whisper.cpp`, "Download" fetches the recommended model with
//! curl and checks its SHA-256 before it is used. Both are stoppable jobs
//! (proc::Job) that end with the app.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// About 4 minutes of 16 kHz mono 16-bit audio.
const MAX_WAV: usize = 8 << 20;
/// A real model is hundreds of MB; anything tiny is a broken download.
const MIN_MODEL: u64 = 10 << 20;
const TOOL: &str = "whisper-cli";

static BUSY: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);

static INSTALL: crate::proc::Job = crate::proc::Job::new();
static DOWNLOAD: crate::proc::Job = crate::proc::Job::new();

/// The model the Download button fetches. Fixed here, never taken from the
/// page: the URL, size and hash are the ones Hugging Face publishes for it.
const MODEL_FILE: &str = "ggml-large-v3-turbo-q5_0.bin";
const MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";
const MODEL_BYTES: u64 = 574_041_195;
const MODEL_SHA256: &str = "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2";
/// brew updates itself first; a slow link can take a while.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(90 * 60);

fn models_dir() -> Option<PathBuf> {
    crate::proc::home().map(|h| h.join(".playdown").join("models"))
}

/// A model is named by its file name only, so a request can never point
/// whisper-cli at a file outside the models folder.
fn valid_model_name(name: &str) -> bool {
    name.ends_with(".bin")
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn valid_lang(lang: &str) -> bool {
    lang == "auto"
        || ((2..=3).contains(&lang.len()) && lang.chars().all(|c| c.is_ascii_lowercase()))
}

/// RIFF/WAVE header of plain PCM (format 1), mono, 16 kHz, 16-bit.
fn valid_wav(b: &[u8]) -> bool {
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    b.len() > 44
        && b.len() <= MAX_WAV
        && &b[0..4] == b"RIFF"
        && &b[8..12] == b"WAVE"
        && &b[12..16] == b"fmt "
        && u16_at(20) == 1
        && u16_at(22) == 1
        && u32_at(24) == 16_000
        && u16_at(34) == 16
}

/// Seconds of audio in a validated WAV.
fn wav_secs(b: &[u8]) -> u64 {
    ((b.len() - 44) / 32_000) as u64
}

/// Join whisper's lines and drop what it prints for non-speech, such as
/// "[BLANK_AUDIO]", "(silence)" or "*music*".
fn clean(raw: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in raw.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            _ => out.push(c),
        }
    }
    let text = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let wrapped = |a: char, b: char| {
        text.starts_with(a) && text.ends_with(b) && text[1..].find(b) == Some(text.len() - 2)
    };
    if text.len() >= 2 && (wrapped('(', ')') || wrapped('*', '*')) {
        return String::new();
    }
    text
}

#[derive(Serialize)]
pub struct VoiceStatus {
    /// Path of whisper-cli, if found.
    cli: Option<String>,
    /// Model files in the models folder, largest first.
    models: Vec<String>,
    models_dir: String,
    /// The Install / Download job is running (Settings reopened mid-way).
    installing: bool,
    downloading: bool,
    /// Homebrew was found, so Install can work.
    brew: bool,
}

fn list_models(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, u64)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            let size = e.metadata().ok().filter(|m| m.is_file())?.len();
            (valid_model_name(&name) && size >= MIN_MODEL).then_some((name, size))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    found.into_iter().map(|(n, _)| n).collect()
}

#[tauri::command]
pub async fn voice_status() -> VoiceStatus {
    tauri::async_runtime::spawn_blocking(|| {
        let dir = models_dir().unwrap_or_default();
        VoiceStatus {
            cli: crate::proc::find_tool(TOOL).map(|p| p.to_string_lossy().into_owned()),
            models: list_models(&dir),
            models_dir: dir.to_string_lossy().into_owned(),
            installing: INSTALL.is_running(),
            downloading: DOWNLOAD.is_running(),
            brew: crate::proc::find_tool("brew").is_some(),
        }
    })
    .await
    .unwrap_or(VoiceStatus {
        cli: None,
        models: Vec::new(),
        models_dir: String::new(),
        installing: false,
        downloading: false,
        brew: false,
    })
}

/// Settings > Voice input > Install: `brew install whisper.cpp`.
/// Ok = the path of whisper-cli.
#[tauri::command]
pub async fn voice_install_cli() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        if let Some(p) = crate::proc::find_tool(TOOL) {
            return Ok(p.to_string_lossy().into_owned());
        }
        let brew = crate::proc::find_tool("brew").ok_or(
            "Homebrew is needed to install whisper.cpp: get it from brew.sh, then try again.",
        )?;
        let out = INSTALL.run(
            Command::new(brew)
                .args(["install", "whisper.cpp"])
                .env("HOMEBREW_NO_ENV_HINTS", "1"),
            INSTALL_TIMEOUT,
        )?;
        if !out.status.success() {
            return Err(last_lines(&crate::proc::failure_text(&out), 4));
        }
        crate::proc::find_tool(TOOL)
            .map(|p| p.to_string_lossy().into_owned())
            .ok_or_else(|| "brew finished but whisper-cli was not found".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// brew prints pages; the end says what went wrong.
fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn part_path(dir: &Path) -> PathBuf {
    dir.join(format!("{MODEL_FILE}.part"))
}

/// Settings > Voice input > Download: the recommended model, into
/// ~/.playdown/models. Written to a .part file (never listed as a model),
/// checked against the published SHA-256, then renamed into place.
/// Ok = the model's file name.
#[tauri::command]
pub async fn voice_download_model() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let dir = models_dir().ok_or("no home folder")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let part = part_path(&dir);
        let res = download_to(&part, MODEL_URL, MODEL_BYTES, MODEL_SHA256)
            .and_then(|()| std::fs::rename(&part, dir.join(MODEL_FILE)).map_err(|e| e.to_string()));
        // A stopped, failed or corrupt download leaves nothing behind.
        let _ = std::fs::remove_file(&part);
        res.map(|()| MODEL_FILE.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn download_to(part: &Path, url: &str, bytes: u64, sha256: &str) -> Result<(), String> {
    let _ = std::fs::remove_file(part);
    let out = DOWNLOAD.run(
        // The system's own curl: an older one earlier on a shell's PATH
        // must not be picked up.
        Command::new(if cfg!(target_os = "macos") {
            "/usr/bin/curl"
        } else {
            "curl"
        })
        .args(["-fL", "--retry", "2", "--retry-delay", "2", "-sS", "-o"])
        .arg(part)
        .arg(url),
        DOWNLOAD_TIMEOUT,
    )?;
    if !out.status.success() {
        return Err(format!(
            "download failed: {}",
            last_lines(&crate::proc::failure_text(&out), 2)
        ));
    }
    let size = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if size != bytes {
        return Err(format!("download is {size} bytes, expected {bytes}"));
    }
    let sum = crate::proc::run(
        Command::new(if cfg!(target_os = "macos") {
            "/usr/bin/shasum"
        } else {
            "shasum"
        })
        .args(["-a", "256"])
        .arg(part),
        Duration::from_secs(120),
    )?;
    let got = String::from_utf8_lossy(&sum.stdout);
    if got.split_whitespace().next() != Some(sha256) {
        return Err("the downloaded model does not match its published checksum".into());
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Progress {
    done: u64,
    total: u64,
}

/// Bytes of the model downloaded so far, polled by Settings.
#[tauri::command]
pub fn voice_download_progress() -> Progress {
    let done = models_dir()
        .and_then(|d| std::fs::metadata(part_path(&d)).ok())
        .map_or(0, |m| m.len());
    Progress {
        done,
        total: MODEL_BYTES,
    }
}

/// Stop the Install ("install") or Download ("download") job.
#[tauri::command]
pub fn voice_setup_stop(job: String) {
    match job.as_str() {
        "install" => INSTALL.stop(),
        "download" => DOWNLOAD.stop(),
        _ => {}
    }
}

/// On quit: no brew or curl keeps running behind the app.
pub fn shutdown() {
    INSTALL.stop();
    DOWNLOAD.stop();
}

/// Removes the temp audio file however the call ends.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(bytes)
}

fn transcribe(cache: &Path, wav: &[u8], model: &str, lang: &str) -> Result<String, String> {
    let cli =
        crate::proc::find_tool(TOOL).ok_or("whisper-cli not found: brew install whisper.cpp")?;
    let model_path = models_dir().ok_or("no home folder")?.join(model);
    if std::fs::metadata(&model_path)
        .map(|m| m.len() < MIN_MODEL)
        .unwrap_or(true)
    {
        return Err(format!("model not found: {}", model_path.display()));
    }
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let file = TempFile(cache.join(format!(
        "clip-{}-{}.wav",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )));
    write_private(&file.0, wav).map_err(|e| e.to_string())?;
    let timeout = Duration::from_secs((30 + 2 * wav_secs(wav)).min(180));
    let out = crate::proc::run(
        Command::new(cli)
            .arg("-m")
            .arg(&model_path)
            .arg("-f")
            .arg(&file.0)
            .args(["-l", lang, "-nt", "-np", "-sns"]),
        timeout,
    )?;
    if !out.status.success() {
        return Err(crate::proc::failure_text(&out));
    }
    Ok(clean(&String::from_utf8_lossy(&out.stdout)))
}

/// Clears the busy flag however the call ends.
struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// Body: the WAV (raw bytes). Headers: `x-model` (a file name in
/// ~/.playdown/models) and `x-lang` ("auto" or a language code).
/// Returns the text, or "" when there was no speech.
#[tauri::command]
pub async fn voice_transcribe(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(wav) = request.body() else {
        return Err("expected the recording as raw bytes".into());
    };
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned()
    };
    let (model, lang) = (header("x-model"), header("x-lang"));
    if !valid_model_name(&model) {
        return Err("invalid model name".into());
    }
    if !valid_lang(&lang) {
        return Err("invalid language".into());
    }
    if !valid_wav(wav) {
        return Err("expected 16 kHz mono 16-bit WAV, at most 8 MB".into());
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("busy".into());
    }
    let busy = Busy;
    let cache = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("voice");
    let wav = wav.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        transcribe(&cache, &wav, &model, &lang)
    })
    .await
    .map_err(|e| e.to_string())?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_lines_keeps_the_end_of_a_long_log() {
        let log = "==> Fetching\n\nline 1\nline 2\nError: no space left\n";
        assert_eq!(last_lines(log, 2), "line 2\nError: no space left");
        assert_eq!(last_lines("one", 4), "one");
        assert_eq!(last_lines("", 4), "");
    }

    #[test]
    fn download_checks_size_and_checksum() {
        let dir = std::env::temp_dir().join(format!("pd-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("model.src");
        std::fs::write(&src, b"hello model").unwrap();
        let url = format!("file://{}", src.display());
        let out = Command::new("shasum")
            .args(["-a", "256"])
            .arg(&src)
            .output()
            .unwrap();
        let real = String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        let wrong = "0".repeat(64);
        let part = dir.join("model.part");

        assert_eq!(download_to(&part, &url, 11, &real), Ok(()));
        let err = download_to(&part, &url, 11, &wrong).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        let err = download_to(&part, &url, 12, &real).unwrap_err();
        assert!(err.contains("expected 12"), "{err}");
        let missing = format!("file://{}", dir.join("nope").display());
        let err = download_to(&part, &missing, 11, &real).unwrap_err();
        assert!(err.starts_with("download failed"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_partial_download_is_never_listed_as_a_model() {
        let dir = std::env::temp_dir().join(format!("pd-part-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = part_path(&dir);
        std::fs::write(&part, vec![0u8; (MIN_MODEL + 1) as usize]).unwrap();
        assert!(list_models(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn wav(secs: f32, rate: u32, channels: u16, bits: u16) -> Vec<u8> {
        let n = (secs * rate as f32) as usize * channels as usize;
        let data = n * (bits as usize / 8);
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * channels as u32 * bits as u32 / 8).to_le_bytes());
        b.extend_from_slice(&(channels * bits / 8).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data as u32).to_le_bytes());
        b.resize(44 + data, 0);
        b
    }

    #[test]
    fn accepts_only_16k_mono_pcm() {
        assert!(valid_wav(&wav(1.0, 16_000, 1, 16)));
        assert!(!valid_wav(&wav(1.0, 48_000, 1, 16)));
        assert!(!valid_wav(&wav(1.0, 16_000, 2, 16)));
        assert!(!valid_wav(&wav(1.0, 16_000, 1, 8)));
        assert!(!valid_wav(b"RIFF"));
        assert!(!valid_wav(&wav(300.0, 16_000, 1, 16)), "over 8 MB");
        assert_eq!(wav_secs(&wav(8.5, 16_000, 1, 16)), 8);
    }

    #[test]
    fn model_and_language_names() {
        assert!(valid_model_name("ggml-large-v3-turbo-q5_0.bin"));
        assert!(!valid_model_name("../ggml.bin"));
        assert!(!valid_model_name("/etc/x.bin"));
        assert!(!valid_model_name(".hidden.bin"));
        assert!(!valid_model_name("model.gguf"));
        assert!(valid_lang("auto") && valid_lang("id") && valid_lang("en") && valid_lang("yue"));
        assert!(!valid_lang("") && !valid_lang("ID") && !valid_lang("e") && !valid_lang("id;rm"));
    }

    #[test]
    fn cleans_whisper_output() {
        assert_eq!(
            clean(" Tolong refactor\n function login.\n"),
            "Tolong refactor function login."
        );
        assert_eq!(clean("[BLANK_AUDIO]\n"), "");
        assert_eq!(clean(" (silence) "), "");
        assert_eq!(clean("*music*"), "");
        assert_eq!(clean("[Music] hello there"), "hello there");
        assert_eq!(clean("call f(x) then (y)"), "call f(x) then (y)");
        assert_eq!(clean("(a) and (b)"), "(a) and (b)");
    }

    #[test]
    fn lists_only_real_models_largest_first() {
        let dir = std::env::temp_dir().join(format!("pd-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sized = |name: &str, len: u64| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_len(len).unwrap();
        };
        sized("ggml-small.bin", MIN_MODEL + 1);
        sized("ggml-large.bin", MIN_MODEL * 3);
        sized("broken.bin", 100);
        sized("notes.txt", MIN_MODEL * 2);
        assert_eq!(list_models(&dir), vec!["ggml-large.bin", "ggml-small.bin"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real tool, when it and a model are installed: speech in, text out,
    /// and the temp file is gone afterwards.
    #[test]
    #[ignore]
    fn live_transcribe() {
        let clip = std::env::var("PD_VOICE_WAV").expect("PD_VOICE_WAV");
        let model = std::env::var("PD_VOICE_MODEL").unwrap_or("ggml-small-q5_1.bin".into());
        let bytes = std::fs::read(clip).unwrap();
        assert!(valid_wav(&bytes));
        let cache = std::env::temp_dir().join(format!("pd-voice-{}", std::process::id()));
        let text = transcribe(&cache, &bytes, &model, "id").unwrap();
        println!("TEXT: {text}");
        assert!(!text.is_empty());
        assert_eq!(
            std::fs::read_dir(&cache).unwrap().count(),
            0,
            "temp file removed"
        );
        let _ = std::fs::remove_dir_all(&cache);
    }
}
