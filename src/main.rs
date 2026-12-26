mod gui;

use serde_json::Value;
use std::error::Error;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

type Res<T> = Result<T, Box<dyn Error>>;

struct Entry {
    id: String,
    title: String,
}

enum Loader {
    SystemdBoot,
    Grub { prefix: &'static str, cfg: &'static str },
}

fn gui() -> bool {
    std::env::args().any(|a| a == "--gui")
}

fn elevate(cmd: &str) -> &str {
    if cmd == "sudo" && gui() { "pkexec" } else { cmd }
}

fn log(line: &str) {
    println!("{line}");
    if let Ok(mut l) = LOG.lock() {
        l.push(line.to_string());
    }
    if let Some(home) = std::env::var_os("HOME") {
        let path = Path::new(&home).join(".kernel-hero.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let time = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0);
            let _ = writeln!(f, "{time} {line}");
        }
    }
}

fn say(text: &str) {
    log(text);
}

fn select(title: &str, items: &[String]) -> Res<usize> {
    println!("\n{title}");
    for (i, item) in items.iter().enumerate() {
        println!("{:3}) {item}", i + 1);
    }
    let n: usize = ask("> ")?.parse()?;
    if n == 0 || n > items.len() {
        return Err("number out of range".into());
    }
    Ok(n - 1)
}

fn capture(cmd: &str, args: &[&str]) -> Res<String> {
    let out = Command::new(elevate(cmd)).args(args).stderr(Stdio::inherit()).output()?;
    if !out.status.success() {
        return Err(format!("`{cmd}` failed ({})", out.status).into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn stream(source: impl Read) {
    for line in BufReader::new(source).split(b'\n').map_while(Result::ok) {
        log(&String::from_utf8_lossy(&line));
    }
}

fn run(cmd: &str, args: &[&str]) -> Res<()> {
    let cmd = elevate(cmd);
    log(&format!("> {cmd} {}", args.join(" ")));
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(if gui() { Stdio::null() } else { Stdio::inherit() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let err = child.stderr.take().ok_or("no stderr")?;
    let reader = std::thread::spawn(move || stream(err));
    stream(child.stdout.take().ok_or("no stdout")?);
    let _ = reader.join();
    if !child.wait()?.success() {
        return Err(format!("`{cmd}` failed").into());
    }
    Ok(())
}

fn exists(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
        || ["/usr/sbin", "/sbin"].iter().any(|d| Path::new(d).join(cmd).is_file())
}

fn ask(prompt: &str) -> Res<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut s = String::new();
    if io::stdin().read_line(&mut s)? == 0 {
        return Err("input closed".into());
    }
    Ok(s.trim().to_string())
}

fn detect_loader() -> Res<Loader> {
    let var = "/sys/firmware/efi/efivars/LoaderInfo-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
    if let Ok(raw) = std::fs::read(var) {
        let text: String = raw.iter().skip(4).filter(|b| **b != 0).map(|b| *b as char).collect();
        if text.starts_with("systemd-boot") {
            return Ok(Loader::SystemdBoot);
        }
    }
    if exists("grub2-reboot") {
        return Ok(Loader::Grub { prefix: "grub2", cfg: "/boot/grub2/grub.cfg" });
    }
    if exists("grub-reboot") {
        return Ok(Loader::Grub { prefix: "grub", cfg: "/boot/grub/grub.cfg" });
    }
    Err("no supported bootloader found (GRUB or systemd-boot)".into())
}

fn parse_menu_line(line: &str) -> Option<Entry> {
    let quoted: Vec<&str> = line.split('\'').collect();
    let title = quoted.get(1)?.to_string();
    let id = line
        .split_once("$menuentry_id_option")
        .and_then(|(_, rest)| rest.split('\'').nth(1))
        .map(str::to_string)
        .unwrap_or_else(|| title.clone());
    Some(Entry { id, title })
}

fn parse_grub_cfg(cfg: &str) -> Vec<Entry> {
    let mut blocks: Vec<Option<String>> = Vec::new();
    let mut entries = Vec::new();
    for line in cfg.lines().map(str::trim) {
        let mut submenu = None;
        if line.starts_with("menuentry ") {
            if let Some(mut e) = parse_menu_line(line) {
                let mut path: Vec<&str> = blocks.iter().flatten().map(String::as_str).collect();
                path.push(&e.id);
                e.id = path.join(">");
                entries.push(e);
            }
        } else if line.starts_with("submenu ") {
            submenu = parse_menu_line(line).map(|e| e.id);
        }
        if line.ends_with('{') {
            blocks.push(submenu);
        } else if line == "}" {
            blocks.pop();
        }
    }
    entries
}

fn bls_entries() -> Res<Vec<Entry>> {
    let files = capture("sudo", &["find", "/boot/loader/entries", "-name", "*.conf"])?;
    let mut entries = Vec::new();
    for file in files.lines() {
        let text = capture("sudo", &["cat", file])?;
        let id = Path::new(file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let title = text
            .lines()
            .find_map(|l| l.strip_prefix("title "))
            .unwrap_or(&id)
            .trim()
            .to_string();
        entries.push(Entry { id, title });
    }
    entries.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(entries)
}

fn boot_entries(loader: &Loader) -> Res<Vec<Entry>> {
    match loader {
        Loader::SystemdBoot => {
            let json: Value = serde_json::from_str(&capture("sudo", &["bootctl", "list", "--json=short"])?)?;
            Ok(json
                .as_array()
                .ok_or("unexpected bootctl output")?
                .iter()
                .filter_map(|e| {
                    let id = e["id"].as_str()?.to_string();
                    let title = e["showTitle"].as_str().or(e["title"].as_str()).unwrap_or(&id).to_string();
                    Some(Entry { id, title })
                })
                .collect())
        }
        Loader::Grub { cfg, .. } => {
            let text = capture("sudo", &["cat", cfg])?;
            if text.lines().any(|l| l.trim() == "blscfg") {
                bls_entries()
            } else {
                Ok(parse_grub_cfg(&text))
            }
        }
    }
}

fn set_boot(entry: &Entry, permanent: bool) -> Res<()> {
    match detect_loader()? {
        Loader::SystemdBoot => {
            let verb = if permanent { "set-default" } else { "set-oneshot" };
            run("sudo", &["bootctl", verb, &entry.id])?;
        }
        Loader::Grub { prefix, .. } => {
            if permanent {
                let conf = std::fs::read_to_string("/etc/default/grub")?;
                let saved = conf.lines().rfind(|l| l.starts_with("GRUB_DEFAULT=")).is_some_and(|l| l.contains("saved"));
                if !saved {
                    return Err("set GRUB_DEFAULT=saved in /etc/default/grub, regenerate grub.cfg, then retry".into());
                }
            }
            let action = if permanent { "set-default" } else { "reboot" };
            run("sudo", &[&format!("{prefix}-{action}"), &entry.id])?;
        }
    }
    say(&format!("Done. Reboot to use: {}", entry.title));
    Ok(())
}

fn choose_kernel() -> Res<()> {
    let entries = boot_entries(&detect_loader()?)?;
    let titles: Vec<String> = entries.iter().map(|e| e.title.clone()).collect();
    let entry = &entries[select("Choose a boot entry", &titles)?];
    let permanent = select("When?", &["Next boot only".to_string(), "Make default".to_string()])? == 1;
    set_boot(entry, permanent)
}

fn running_kernel() -> String {
    capture("uname", &["-r"]).unwrap_or_default().trim().to_string()
}

// True when the kernel image is still on disk
fn has_image(version: &str) -> bool {
    Path::new(&format!("/boot/vmlinuz-{version}")).exists()
        || Path::new(&format!("/lib/modules/{version}/vmlinuz")).exists()
}

fn installed_versions() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir("/lib/modules")
        .into_iter()
        .flatten()
        .filter_map(|d| Some(d.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|v| has_image(v))
        .collect();
    v.sort();
    v
}

// Every apt package that belongs to one kernel version
fn apt_packages(version: &str) -> Res<Vec<String>> {
    let list = capture("dpkg-query", &["-W", "-f", "${db:Status-Abbrev}|${Package}\n", "linux-*"])?;
    let suffix = format!("-{version}");
    let base = version.rsplit_once('-').map_or(version, |(base, _)| base);
    let base_suffix = format!("-{base}");
    let base_prefix = format!("{base}-");
    let base_is_shared = installed_versions()
        .iter()
        .any(|v| v != version && v.starts_with(&base_prefix));

    let mut packages = Vec::new();
    for line in list.lines() {
        let Some((status, name)) = line.split_once('|') else {
            continue;
        };
        // "i" is installed, "r" is removed but with config files left
        if !status.starts_with('i') && !status.starts_with('r') {
            continue;
        }
        let is_shared_part = name.contains("headers") || name.contains("tools");
        let is_base_package = is_shared_part && name.ends_with(&base_suffix) && !base_is_shared;
        if name.ends_with(&suffix) || is_base_package {
            packages.push(name.to_string());
        }
    }
    Ok(packages)
}

// Purges a kernel and stops apt from installing its unsigned twin instead
fn apt_removal_plan(version: &str, running: &str) -> Res<(Vec<String>, String)> {
    let packages = apt_packages(version)?;
    if packages.is_empty() {
        return Err("no package owns this kernel; not removing it".into());
    }
    let mut args = vec!["purge".to_string()];
    args.extend(packages);

    let unsigned = format!("linux-image-unsigned-{version}");
    let is_listed = args.contains(&unsigned);
    if !is_listed && capture("apt-cache", &["show", &unsigned]).is_ok() {
        args.push(format!("{unsigned}-"));
    }

    let mut simulation = vec!["-s"];
    simulation.extend(args.iter().map(String::as_str));
    let plan = capture("apt-get", &simulation)?;
    let changes: Vec<&str> = plan
        .lines()
        .filter(|l| l.starts_with("Remv ") || l.starts_with("Purg ") || l.starts_with("Inst "))
        .collect();
    let removes_running = changes
        .iter()
        .any(|l| !l.starts_with("Inst ") && l.contains(running));
    if removes_running {
        return Err("this would also remove the running kernel".into());
    }

    let mut command = vec!["apt-get".to_string(), "-y".to_string()];
    command.extend(args);
    Ok((command, changes.join("\n")))
}

fn removal_plan(version: &str) -> Res<(Vec<String>, String)> {
    let running = running_kernel();
    if running.is_empty() || version == running {
        return Err("the running kernel cannot be removed".into());
    }
    if installed_versions().len() < 2 {
        return Err("refusing to remove the only other bootable kernel".into());
    }
    let words = |s: &[&str]| s.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    if exists("apt-get") {
        apt_removal_plan(version, &running)
    } else {
        let file = format!("/lib/modules/{version}/vmlinuz");
        let (query, base): (Result<String, _>, Vec<&str>) = if exists("pacman") {
            (capture("pacman", &["-Qqo", &file]), vec!["pacman", "-R", "--noconfirm"])
        } else if exists("dnf") {
            (capture("rpm", &["-qf", &file]), vec!["dnf", "remove", "-y"])
        } else {
            (capture("rpm", &["-qf", &file]), vec!["zypper", "--non-interactive", "remove"])
        };
        let pkg = query.map_err(|_| "no package owns this kernel; not removing it")?.trim().to_string();
        let mut cmd = words(&base);
        cmd.push(pkg.clone());
        Ok((cmd, format!("{pkg} and anything that depends on it")))
    }
}

fn remove_kernel(cmd: &[String]) -> Res<()> {
    let args: Vec<&str> = cmd.iter().map(String::as_str).collect();
    run("sudo", &args)?;
    say("Kernel removed.");
    Ok(())
}

fn remove_menu() -> Res<()> {
    let versions = installed_versions();
    let (cmd, what) = removal_plan(&versions[select("Remove which kernel?", &versions)?])?;
    if select(&format!("This changes:\n{what}\nContinue?"), &["No".to_string(), "Yes".to_string()])? == 1 {
        remove_kernel(&cmd)?;
    }
    Ok(())
}

fn show_installed() -> Res<()> {
    let running = capture("uname", &["-r"])?;
    let versions = installed_versions();
    let list: Vec<String> = versions
        .iter()
        .map(|v| if v == running.trim() { format!("{v}  <- running") } else { v.clone() })
        .collect();
    say(&format!("Installed kernels:\n{}", list.join("\n")));
    Ok(())
}

fn latest_release() -> Res<(String, String)> {
    let body = capture("curl", &["-fsSL", "https://www.kernel.org/releases.json"])?;
    let json: Value = serde_json::from_str(&body)?;
    let version = json["latest_stable"]["version"].as_str().ok_or("no latest version")?;
    let url = json["releases"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["version"].as_str() == Some(version)))
        .and_then(|r| r["source"].as_str())
        .ok_or("no source URL")?;
    Ok((version.to_string(), url.to_string()))
}

fn download_source() -> Res<()> {
    let (version, url) = latest_release()?;
    download(&version, &url)
}

fn download(version: &str, url: &str) -> Res<()> {
    let (base, file) = url.rsplit_once('/').ok_or("bad URL")?;
    say(&format!("Downloading Linux {version}..."));
    run("curl", &["-fL", "-sS", "-C", "-", "-o", &format!("{file}.part"), url])?;

    let sums = capture("curl", &["-fsSL", &format!("{base}/sha256sums.asc")])?;
    let expected = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, name)| *name == file)
        .map(|(hash, _)| hash)
        .ok_or("checksum not published yet; kept the .part file")?;
    let actual = capture("sha256sum", &[&format!("{file}.part")])?;
    if actual.split_whitespace().next() != Some(expected) {
        return Err("checksum mismatch; delete the .part file and retry".into());
    }
    std::fs::rename(format!("{file}.part"), file)?;
    say(&format!("Saved and verified: {file}"));
    Ok(())
}

fn install_distro_kernel() -> Res<()> {
    let os = std::fs::read_to_string("/etc/os-release")?;
    if exists("apt-get") {
        let ubuntu = os.lines().any(|l| l.starts_with("ID") && l.contains("ubuntu"));
        let arch = capture("dpkg", &["--print-architecture"])?;
        let debian_pkg = format!("linux-image-{}", arch.trim());
        let pkg = if ubuntu { "linux-generic" } else { &debian_pkg };
        run("sudo", &["apt-get", "update"])?;
        run("sudo", &["apt-get", "install", "-y", pkg])
    } else if exists("dnf") {
        run("sudo", &["dnf", "upgrade", "-y", "--refresh", "kernel*"])
    } else if exists("pacman") {
        run("sudo", &["pacman", "-Syu", "--noconfirm", "linux"])
    } else if exists("zypper") {
        run("sudo", &["zypper", "--non-interactive", "install", "kernel-default"])
    } else {
        Err("unsupported package manager".into())
    }
}

fn kernel_org_list() -> Res<()> {
    let body = capture("curl", &["-fsSL", "https://www.kernel.org/releases.json"])?;
    let json: Value = serde_json::from_str(&body)?;
    let found: Vec<(&str, &str, &str)> = json["releases"]
        .as_array()
        .ok_or("unexpected kernel.org data")?
        .iter()
        .filter_map(|r| Some((r["version"].as_str()?, r["moniker"].as_str()?, r["source"].as_str()?)))
        .collect();
    let titles: Vec<String> = found.iter().map(|(v, m, _)| format!("{v}  ({m})")).collect();
    let (version, _, url) = found[select("Pick a version to download its source", &titles)?];
    download(version, url)
}

fn repo_kernels() -> Res<Vec<(String, String)>> {
    let mut found = Vec::new();
    if exists("apt-cache") {
        for line in capture("apt-cache", &["search", "--names-only", "^linux-image-[0-9]"])?.lines() {
            if let Some(name) = line.split_whitespace().next().filter(|n| !n.contains("-dbg")) {
                found.push((name.to_string(), name.to_string()));
            }
        }
    } else if exists("dnf") {
        for line in capture("dnf", &["-q", "list", "--showduplicates", "kernel"])?.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if let [name, version, ..] = cols[..] {
                if let Some(arch) = name.strip_prefix("kernel.").filter(|a| *a != "src") {
                    let spec = format!("kernel-{version}.{arch}");
                    found.push((spec.clone(), spec));
                }
            }
        }
    } else if exists("pacman") {
        let known = ["linux", "linux-lts", "linux-zen", "linux-hardened", "linux-rt", "linux-rt-lts"];
        for name in capture("pacman", &["-Slq"])?.lines().filter(|n| known.contains(n)) {
            found.push((name.to_string(), name.to_string()));
        }
    } else if exists("zypper") {
        let out = capture("zypper", &["--quiet", "search", "-s", "-x", "kernel-default", "kernel-longterm"])?;
        for line in out.lines() {
            let c: Vec<&str> = line.split('|').map(str::trim).collect();
            if c.len() >= 6 && c[2] == "package" {
                found.push((format!("{} {}", c[1], c[3]), format!("{}={}", c[1], c[3])));
            }
        }
    } else {
        return Err("unsupported package manager".into());
    }
    found.sort();
    found.dedup();
    if found.is_empty() {
        return Err("no kernels found; refresh your package lists and retry".into());
    }
    Ok(found)
}

fn install_chosen() -> Res<()> {
    let found = repo_kernels()?;
    let titles: Vec<String> = found.iter().map(|(label, _)| label.clone()).collect();
    let (label, spec) = &found[select("Kernels you can install", &titles)?];
    if select(&format!("Install {label}?"), &["No".to_string(), "Yes, install".to_string()])? != 1 {
        return Ok(());
    }
    let args: Vec<&str> = if exists("apt-get") {
        vec!["apt-get", "install", "-y", spec]
    } else if exists("dnf") {
        vec!["dnf", "install", "-y", spec]
    } else if exists("pacman") {
        vec!["pacman", "-Syu", "--noconfirm", spec]
    } else {
        vec!["zypper", "--non-interactive", "install", "--oldpackage", spec]
    };
    run("sudo", &args)?;
    say(&format!("Installed {label}. Now use 'Choose boot kernel' to run it."));
    Ok(())
}

fn main() {
    if gui() {
        if let Some(home) = std::env::var_os("HOME") {
            let _ = std::env::set_current_dir(Path::new(&home).join("Downloads"));
        }
        if let Err(e) = gui::start() {
            eprintln!("Cannot open window: {e}");
        }
        return;
    }
    let menu = ["Show installed kernels", "Choose boot kernel", "Check latest kernel",
        "Install latest distro kernel", "Download latest kernel.org source", "List all installable kernels",
        "List all kernel.org releases", "Remove a kernel", "Quit"]
        .map(String::from);
    loop {
        let Ok(choice) = select("What do you want to do?", &menu) else { break };
        let result = match choice {
            0 => show_installed(),
            1 => choose_kernel(),
            2 => latest_release().map(|(v, u)| say(&format!("Latest stable: {v}\n{u}"))),
            3 => match select("Install the newest distro kernel? This can take several minutes and upgrades packages (on Arch, the whole system).",
                &["No".to_string(), "Yes, install".to_string()]) {
                Ok(1) => install_distro_kernel().map(|()| say("Install finished.")),
                _ => Ok(()),
            },
            4 => download_source(),
            5 => install_chosen(),
            6 => kernel_org_list(),
            7 => remove_menu(),
            _ => break,
        };
        if let Err(e) = result {
            say(&format!("Error: {e}"));
        }
    }
}