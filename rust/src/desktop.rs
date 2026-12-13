use anyhow::{Context, Result};
use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
};
use zbus::blocking::{Connection, Proxy};

const SERVICE: &str = "ai.blueview.ReadAloud";
const PATH: &str = "/ReadAloud";
pub enum Action {
    Start(String, String),
    Control(String),
    Read(String),
    Copy(String),
}
struct Service(mpsc::Sender<Action>);
#[zbus::interface(name = "ai.blueview.ReadAloud")]
impl Service {
    fn control(&self, action: &str) -> bool {
        matches!(action, "start" | "pause" | "previous" | "next")
            && self.0.send(Action::Control(action.into())).is_ok()
    }
    fn read(&self, text: String) {
        let _ = self.0.send(Action::Read(text));
    }
    fn start(&self) {
        let _ = self
            .0
            .send(Action::Start(clipboard(false), clipboard(true)));
    }
    fn copied(&self, text: String) {
        let _ = self.0.send(Action::Copy(text));
    }
}
pub fn serve(bus: &Connection, tx: mpsc::Sender<Action>) -> Result<()> {
    bus.object_server().at(PATH, Service(tx))?;
    bus.request_name(SERVICE)?;
    Ok(())
}
pub fn remote(bus: &Connection, args: &[String]) -> Result<bool> {
    let proxy = Proxy::new(bus, SERVICE, PATH, SERVICE)?;
    let names = zbus::blocking::fdo::DBusProxy::new(bus)?;
    if !names.name_has_owner(SERVICE.try_into()?)? {
        return Ok(false);
    }
    match args {
        [s] if s == "--start" => proxy.call::<_, _, ()>("Start", &())?,
        [s] if matches!(s.as_str(), "--pause" | "--previous" | "--next") => {
            let _: bool = proxy.call("Control", &(s.trim_start_matches("--"),))?;
        }
        [s] if s == "--clipboard-event" => {
            if std::env::var("CLIPBOARD_STATE").as_deref() == Ok("data") {
                let mut bytes = Vec::new();
                std::io::stdin().take(256001).read_to_end(&mut bytes)?;
                proxy.call::<_, _, ()>("Copied", &(String::from_utf8_lossy(&bytes).as_ref(),))?;
            }
        }
        _ => {
            let t = initial(args);
            proxy.call::<_, _, ()>("Read", &(t,))?;
        }
    };
    Ok(true)
}
pub fn clipboard(primary: bool) -> String {
    let mut cmd = Command::new("timeout");
    cmd.args(["1", "wl-paste", "--no-newline", "--type", "text"]);
    if primary {
        cmd.arg("--primary");
    }
    let Ok(mut child) = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return String::new();
    };
    let mut data = Vec::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(256001).read_to_end(&mut data);
    }
    let _ = child.wait();
    String::from_utf8_lossy(&data).into_owned()
}
pub fn initial(args: &[String]) -> String {
    if let [flag, text] = args
        && flag == "--text"
    {
        return text.clone();
    }
    let copy = clipboard(false);
    if args
        .first()
        .is_some_and(|s| s == "--clipboard" || (s == "--start" && !copy.trim().is_empty()))
    {
        return copy;
    }
    let selected = clipboard(true);
    if selected.trim().is_empty() {
        copy
    } else {
        selected
    }
}
pub struct Watch(Child);
impl Watch {
    pub fn start() -> Result<Self> {
        Ok(Self(
            Command::new("wl-paste")
                .args(["--type", "text", "--watch"])
                .arg(std::env::current_exe()?)
                .arg("--clipboard-event")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        ))
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}
fn config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
}
fn state() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
}
pub fn dimensions() -> (f32, f32) {
    let s =
        fs::read_to_string(config().join("BlueView/omarchy-read-aloud.conf")).unwrap_or_default();
    let field = |key: &str, default: f32| {
        s.lines()
            .find_map(|l| l.strip_prefix(key)?.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    (
        field("cardWidth=", 242.).clamp(242., 4096.),
        field("expandedHeight=", 203.).clamp(150., 2160.),
    )
}
pub fn save_size(w: f32, h: f32) {
    save_card_settings(&[
        ("cardWidth", format!("{w:.0}")),
        ("expandedHeight", format!("{h:.0}")),
    ]);
}
pub fn speed_step() -> u8 {
    fs::read_to_string(config().join("BlueView/omarchy-read-aloud.conf"))
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("speedTenths=")?.parse().ok())
        .filter(|n| (5..=20).contains(n))
        .unwrap_or(10)
}
pub fn save_speed(step: u8) {
    save_card_settings(&[("speedTenths", step.to_string())]);
}
pub fn preferred_speaker(locale: &str) -> Option<String> {
    let key = format!("speaker-{locale}=");
    fs::read_to_string(config().join("BlueView/omarchy-read-aloud.conf"))
        .ok()?
        .lines()
        .find_map(|s| s.strip_prefix(&key).map(str::to_owned))
}
pub fn save_speaker(locale: &str, id: &str) {
    save_card_settings(&[(&format!("speaker-{locale}"), id.into())]);
}
fn save_card_settings(fields: &[(&str, String)]) {
    let dir = config().join("BlueView");
    let _ = fs::create_dir_all(&dir);
    let dest = dir.join("omarchy-read-aloud.conf");
    let old = fs::read_to_string(&dest).unwrap_or_default();
    let mut lines = old
        .lines()
        .filter(|s| {
            !fields
                .iter()
                .any(|(name, _)| s.split_once('=').is_some_and(|(key, _)| key == *name))
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let at = if let Some(i) = lines.iter().position(|s| s == "[PlaybackCard]") {
        i + 1
    } else {
        lines.push("[PlaybackCard]".into());
        lines.len()
    };
    lines.splice(
        at..at,
        fields.iter().map(|(key, value)| format!("{key}={value}")),
    );
    let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
        let _ = fs::rename(tmp, dest);
    }
}
pub fn dark() -> Option<bool> {
    let s = fs::read_to_string(state().join("omarchy/current/theme/colors.toml")).ok()?;
    let hex = s.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "background").then(|| v.trim().trim_matches('"').trim_start_matches('#'))
    })?;
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    Some(((rgb >> 16) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114) < 128000)
}
pub fn rounding() -> f32 {
    let v = Command::new("hyprctl")
        .args(["-j", "getoption", "decoration:rounding"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok());
    v.and_then(|v| v["int"].as_i64()).unwrap_or(8).clamp(0, 32) as f32
}
pub fn geometry(action: &str) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let lua = format!(
        "for _, w in ipairs(hl.get_windows({{class='omarchy-read-aloud'}})) do if w.pid=={} then {} break end end",
        std::process::id(),
        action
    );
    let _ = Command::new("hyprctl")
        .args(["eval", &lua])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
pub fn size(w: f32, h: f32) {
    geometry(&format!(
        "if w.fullscreen==0 then local x=w.at.x+w.size.x-{w:.0}; local y=w.at.y; hl.dispatch(hl.dsp.window.resize({{x={w:.0},y={h:.0},window=w}})); hl.dispatch(hl.dsp.window.move({{x=x,y=y,window=w}})) end"
    ));
}
pub fn opacity_available() -> bool {
    config()
        .join("omarchy/plugins/bvos.window-opacity/manifest.json")
        .is_file()
}
pub fn opacity() -> Result<()> {
    let get = |a: &[&str]| -> Result<serde_json::Value> {
        Ok(serde_json::from_slice(
            &Command::new("hyprctl").args(a).output()?.stdout,
        )?)
    };
    let clients = get(&["-j", "clients"])?;
    let pid = std::process::id();
    let w = clients
        .as_array()
        .and_then(|a| a.iter().find(|v| v["pid"].as_u64() == Some(pid as u64)))
        .context("Window unavailable")?;
    let address = w["address"].as_str().context("Missing window address")?;
    let def = (get(&["-j", "getoption", "decoration:active_opacity"])?["float"]
        .as_f64()
        .unwrap_or(1.)
        * 100.)
        .round() as i64;
    let data = fs::read(state().join("bvos/window-opacity.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .unwrap_or_default();
    let app = data["apps"]["omarchy-read-aloud"].as_i64();
    let win = &data["windows"][address];
    let instance = win["pid"].as_str() == Some(&pid.to_string());
    let value = if instance {
        win["value"].as_i64()
    } else {
        None
    }
    .or(app)
    .unwrap_or(def);
    let pid = pid.to_string();
    let value = value.to_string();
    let remembered = if app.is_some() { "yes" } else { "no" };
    let mut call = Command::new("omarchy-shell");
    call.args([
        "bvos-window-opacity",
        "show",
        address,
        &pid,
        "omarchy-read-aloud",
        &value,
    ]);
    let default = def.to_string();
    let send = |args: &[&str]| -> Result<std::process::Output> {
        Ok(Command::new(call.get_program())
            .args(call.get_args())
            .args(args)
            .output()?)
    };
    let mut reply = send(&[remembered])?;
    let message = |r: &std::process::Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&r.stdout),
            String::from_utf8_lossy(&r.stderr)
        )
    };
    // Some panel versions also take the desktop's default opacity before the remember flag.
    if !reply.status.success()
        && message(&reply)
            .to_ascii_lowercase()
            .contains("too few arguments")
    {
        reply = send(&[&default, remembered])?;
    }
    anyhow::ensure!(
        reply.status.success() && reply.stdout.trim_ascii() != b"busy",
        "Window opacity: {}",
        message(&reply).trim()
    );
    Ok(())
}
