use super::*;
use eframe::egui;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Tab { Installed, Boot, Available, Upstream }

#[derive(Default)]
struct Data {
    busy: bool,
    running: String,
    installed: Vec<String>,
    boot: Vec<Arc<Entry>>,
    repo: Vec<(String, String)>,
    upstream: Vec<(String, String, String)>,
    confirm: Option<(String, Vec<String>)>,
}

struct App {
    data: Arc<Mutex<Data>>,
    tab: Tab,
    filter: String,
}

pub fn start() -> eframe::Result<()> {
    let data = Data { running: running_kernel(), installed: installed_versions(), ..Default::default() };
    log(&format!("Kernel in use: {}", data.running));
    let app = App { data: Arc::new(Mutex::new(data)), tab: Tab::Installed, filter: String::new() };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([760.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("Kernel Hero", options, Box::new(|_| Ok(Box::new(app))))
}

fn upstream_list() -> Res<Vec<(String, String, String)>> {
    let body = capture("curl", &["-fsSL", "https://www.kernel.org/releases.json"])?;
    let json: Value = serde_json::from_str(&body)?;
    Ok(json["releases"].as_array().ok_or("unexpected kernel.org data")?.iter()
        .filter_map(|r| Some((r["version"].as_str()?.into(), r["moniker"].as_str()?.into(), r["source"].as_str()?.into())))
        .collect())
}

impl App {
    fn task(&self, ctx: &egui::Context, name: String, job: impl FnOnce(&Mutex<Data>) -> Res<()> + Send + 'static) {
        let (data, ctx) = (self.data.clone(), ctx.clone());
        data.lock().unwrap().busy = true;
        std::thread::spawn(move || {
            log(&format!("--- {name}"));
            match job(&data) {
                Ok(()) => log(&format!("--- Finished: {name}")),
                Err(e) => log(&format!("ERROR: {e}")),
            }
            let installed = installed_versions();
            let mut d = data.lock().unwrap();
            d.installed = installed;
            d.busy = false;
            ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let shared = self.data.clone();
        let d = shared.lock().unwrap();
        let idle = !d.busy && d.confirm.is_none();
        if d.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        type Job = Box<dyn FnOnce(&Mutex<Data>) -> Res<()> + Send>;
        let mut job: Option<(String, Job)> = None;
        let mut dismiss = false;

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Kernel in use:");
                ui.strong(&d.running);
                if d.busy {
                    ui.spinner();
                    ui.label("Working...");
                }
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Installed, "Installed");
                ui.selectable_value(&mut self.tab, Tab::Boot, "Boot menu");
                ui.selectable_value(&mut self.tab, Tab::Available, "Available");
                ui.selectable_value(&mut self.tab, Tab::Upstream, "kernel.org");
            });
        });

        egui::TopBottomPanel::bottom("logs").resizable(true).default_height(180.0).show(ctx, |ui| {
            let lines = LOG.lock().unwrap();
            ui.horizontal(|ui| {
                ui.strong("Logs");
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(lines.join("\n"));
                }
                ui.label("Also saved to ~/.kernel-hero.log");
            });
            let height = ui.text_style_height(&egui::TextStyle::Monospace);
            egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(true)
                .show_rows(ui, height, lines.len(), |ui, range| {
                    for line in &lines[range] {
                        ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                    }
                });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_enabled_ui(idle, |ui| match self.tab {
                    Tab::Installed => {
                        for v in &d.installed {
                            ui.horizontal(|ui| {
                                let used = *v == d.running;
                                if ui.add_enabled(!used, egui::Button::new("Remove")).clicked() {
                                    let v = v.clone();
                                    job = Some((format!("Check removal of {v}"), Box::new(move |data| {
                                        let (cmd, what) = removal_plan(&v)?;
                                        data.lock().unwrap().confirm = Some((what, cmd));
                                        Ok(())
                                    })));
                                }
                                ui.label(v);
                                if used {
                                    ui.strong("(in use)");
                                }
                            });
                        }
                    }
                    Tab::Boot => {
                        if ui.button("Load boot menu").clicked() {
                            job = Some(("Load boot menu".into(), Box::new(|data| {
                                let found = boot_entries(&detect_loader()?)?;
                                data.lock().unwrap().boot = found.into_iter().map(Arc::new).collect();
                                Ok(())
                            })));
                        }
                        for e in &d.boot {
                            ui.horizontal(|ui| {
                                for (text, permanent) in [("Boot once", false), ("Make default", true)] {
                                    if ui.button(text).clicked() {
                                        let e = e.clone();
                                        job = Some((format!("{text}: {}", e.title), Box::new(move |_| set_boot(&e, permanent))));
                                    }
                                }
                                ui.label(&e.title);
                            });
                        }
                    }
                    Tab::Available => {
                        ui.horizontal(|ui| {
                            if ui.button("Fetch list").clicked() {
                                job = Some(("Fetch kernel packages".into(), Box::new(|data| {
                                    let found = repo_kernels()?;
                                    data.lock().unwrap().repo = found;
                                    Ok(())
                                })));
                            }
                            if ui.button("Install latest").clicked() {
                                job = Some(("Install latest distro kernel (may upgrade other packages)".into(), Box::new(|_| install_distro_kernel())));
                            }
                            ui.label("Search:");
                            ui.text_edit_singleline(&mut self.filter);
                        });
                        for (label, spec) in d.repo.iter().filter(|r| r.0.contains(&self.filter)) {
                            ui.horizontal(|ui| {
                                if ui.button("Install").clicked() {
                                    let base: &[&str] = if exists("apt-get") { &["apt-get", "install", "-y"] }
                                        else if exists("dnf") { &["dnf", "install", "-y"] }
                                        else if exists("pacman") { &["pacman", "-Syu", "--noconfirm"] }
                                        else { &["zypper", "--non-interactive", "install", "--oldpackage"] };
                                    let mut cmd: Vec<String> = base.iter().map(|s| s.to_string()).collect();
                                    cmd.push(spec.clone());
                                    job = Some((format!("Install {label}"), Box::new(move |_| {
                                        run("sudo", &cmd.iter().map(String::as_str).collect::<Vec<_>>())
                                    })));
                                }
                                ui.label(label);
                            });
                        }
                    }
                    Tab::Upstream => {
                        if ui.button("Fetch releases").clicked() {
                            job = Some(("Fetch kernel.org releases".into(), Box::new(|data| {
                                let found = upstream_list()?;
                                data.lock().unwrap().upstream = found;
                                Ok(())
                            })));
                        }
                        ui.label("Downloads source code to ~/Downloads. It does not build or install it.");
                        for (version, kind, url) in &d.upstream {
                            ui.horizontal(|ui| {
                                if ui.button("Download").clicked() {
                                    let (v, u) = (version.clone(), url.clone());
                                    job = Some((format!("Download {v}"), Box::new(move |_| download(&v, &u))));
                                }
                                ui.label(format!("{version} ({kind})"));
                            });
                        }
                    }
                });
            });
        });

        if let Some((what, cmd)) = &d.confirm {
            egui::Window::new("Remove kernel?").collapsible(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("These packages will change:");
                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| ui.monospace(what));
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        dismiss = true;
                    }
                    if ui.button("Remove").clicked() {
                        let cmd = cmd.clone();
                        job = Some(("Remove kernel".into(), Box::new(move |_| remove_kernel(&cmd))));
                        dismiss = true;
                    }
                });
            });
        }

        drop(d);
        if dismiss {
            shared.lock().unwrap().confirm = None;
        }
        if let Some((name, job)) = job {
            self.task(ctx, name, job);
        }
    }
}
