//! Compose project tools and preview for removing a stack.

use super::theme::{DANGER, MUTED, WHITE, card, field, primary_button};
use crate::compose::{
    ComposeOperation, ComposeOutput, ComposeOutputs, ComposeProject, ComposeStatus,
};
use crate::process::elapsed_label;
use eframe::egui::{self, Button, RichText, Ui};
use std::time::SystemTime;

#[derive(Default)]
pub(super) struct ComposeForm {
    file: String,
    name: String,
    pending_down: Option<RemovalPreview>,
    #[cfg(windows)]
    browse_error: Option<String>,
}

struct RemovalPreview {
    project: ComposeProject,
    requested_at: SystemTime,
}

impl ComposeForm {
    pub(super) fn project(&self) -> Option<ComposeProject> {
        ComposeProject::new(&self.file, &self.name).ok()
    }

    pub(super) fn restore(&mut self, project: Option<&ComposeProject>) {
        *self = Self::default();
        if let Some(project) = project {
            self.file = project.file().into();
            self.name = project.name().into();
        }
    }

    pub(super) fn cancel_removal(&mut self) {
        self.pending_down = None;
    }

    pub(super) fn removal_pending(&self) -> bool {
        self.pending_down.is_some()
    }

    /// Displays the project controls and returns an explicitly requested operation.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        ready: bool,
        rdockerd_active: bool,
        target: &str,
        output: Option<(&ComposeProject, &ComposeOutputs)>,
    ) -> Option<(ComposeProject, ComposeOperation)> {
        use ComposeOperation as Op;
        let (project, outputs, action) = card()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(target).strong());
                field(ui, "Compose file", &mut self.file, "/path/to/compose.yaml");
                #[cfg(windows)]
                self.browse_file(ui);
                field(
                    ui,
                    "Project name (optional)",
                    &mut self.name,
                    "Let Compose choose",
                );
                let project = ComposeProject::new(&self.file, &self.name);
                if !self.file.trim().is_empty()
                    && let Err(error) = project
                {
                    ui.colored_label(DANGER, error);
                }
                if let Ok(project) = &project
                    && project.file() != self.file.trim()
                {
                    ui.label(RichText::new(format!("Engine file · {}", project.file())).color(MUTED));
                }
                let outputs = output
                    .filter(|(owner, _)| project.as_ref().is_ok_and(|selected| selected == *owner))
                    .map(|(_, result)| result);
                let enabled = ready && project.is_ok();
                let verified = outputs
                    .filter(|outputs| !outputs.status_is_stale())
                    .and_then(ComposeOutputs::status_data);
                if verified.is_none() {
                    ui.label(RichText::new("Check project to verify the file and see service status.").color(MUTED));
                }
                let capabilities = if rdockerd_active {
                    "The active rdockerd engine supports image-only services with networking disabled. Build, volumes, ports and health checks require Docker Engine."
                } else {
                    "The Rust engine (rdockerd) supports image-only services with networking disabled. Build, volumes, ports and health checks require Docker Engine."
                };
                ui.label(RichText::new(capabilities).color(MUTED));
                let containers_found = verified.is_none_or(|status| !status.containers.is_empty());
                let mut action = None;
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, enabled, Op::Up.label()).clicked() {
                        action = Some(Op::Up);
                    }
                    for (label, operation, available) in [
                        (Op::BuildUp.label(), Op::BuildUp, !rdockerd_active),
                        (Op::Status.label(), Op::Status, true),
                        (Op::Logs.label(), Op::Logs, containers_found),
                        (Op::Stop.label(), Op::Stop, can_stop(verified)),
                        (Op::Restart.label(), Op::Restart, containers_found),
                        ("Preview removal", Op::Down, true),
                    ] {
                        let button = ui.add_enabled(enabled && available, Button::new(label));
                        if button.clicked() {
                            action = Some(operation);
                        } else if enabled && !available {
                            button.on_disabled_hover_text(match operation {
                                Op::BuildUp => "Build requires Docker Engine. The active engine is rdockerd.",
                                Op::Stop => "No active containers in the last check. Refresh for current status.",
                                _ => "No project containers in the last check. Refresh for current status.",
                            });
                        }
                    }
                });
                (project.ok(), outputs, action)
            })
            .inner;

        if let (Some(project), Some(outputs)) = (&project, outputs) {
            if let Some(output) = &outputs.status {
                if let Some(status) = outputs.status_data() {
                    show_status(ui, project, output, status, outputs.status_is_stale());
                } else {
                    show_output(ui, "Project status", project, output);
                }
            }
            if let Some(output) = &outputs.operation {
                show_output(ui, "Last lifecycle action", project, output);
            }
            if let Some(output) = &outputs.logs {
                show_output(ui, "Logs", project, output);
            }
        }

        if let (Some(project), Some(action)) = (project.as_ref(), action) {
            if action == Op::Down {
                self.pending_down = Some(RemovalPreview {
                    project: project.clone(),
                    requested_at: SystemTime::now(),
                });
                return Some((project.clone(), Op::Status));
            }
            self.cancel_removal();
            return Some((project.clone(), action));
        }

        let pending = self.pending_down.as_ref()?;
        if project.as_ref() != Some(&pending.project) {
            self.cancel_removal();
            return None;
        }
        let fresh = outputs.filter(|outputs| {
            outputs
                .status
                .as_ref()
                .is_some_and(|result| result.completed_at >= pending.requested_at)
        });
        let Some(outputs) = fresh else {
            if ready {
                self.cancel_removal();
            }
            return None;
        };
        let Some(status) = outputs.status_data() else {
            self.cancel_removal();
            return None;
        };
        let confirmed = pending.project.confirm_name(&status.name);
        let dialog = removal_dialog(
            ui,
            target,
            &pending.project,
            status,
            ready,
            confirmed.is_some(),
        );
        if dialog.1 {
            self.cancel_removal();
            return confirmed.map(|project| (project, Op::Down));
        }
        if dialog.0 {
            self.cancel_removal();
        }
        None
    }

    #[cfg(windows)]
    fn browse_file(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Browse Windows files").clicked() {
                match windows_picker::choose_compose_file() {
                    Ok(Some(file)) => {
                        self.file = file;
                        self.browse_error = None;
                    }
                    Ok(None) => self.browse_error = None,
                    Err(error) => self.browse_error = Some(error),
                }
            }
            ui.label(
                RichText::new(
                    r"C:\project\compose.yaml opens as /mnt/c/project/compose.yaml in WSL.",
                )
                .color(MUTED),
            );
        });
        if let Some(error) = &self.browse_error {
            ui.colored_label(DANGER, error);
        }
    }
}

fn can_stop(status: Option<&ComposeStatus>) -> bool {
    status.is_none_or(|status| {
        status
            .containers
            .iter()
            .any(|container| !matches!(container.state.as_str(), "created" | "dead" | "exited"))
    })
}

fn show_status(
    ui: &mut Ui,
    project: &ComposeProject,
    output: &ComposeOutput,
    status: &ComposeStatus,
    stale: bool,
) {
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let count = status.containers.len();
        let running = status
            .containers
            .iter()
            .filter(|container| container.state == "running")
            .count();
        let summary = format!(
            "Containers · {running} running of {count}    Configured services · {}",
            status.services.len()
        );
        let details = project_details(project, Some(&status.name), output);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Project status").strong());
            if ui.button("Copy status").clicked() {
                let text = output.result.as_deref().unwrap_or_default();
                ui.ctx().copy_text(format!("{details}\n{summary}\n{text}"));
            }
        });
        ui.label(RichText::new(details).color(MUTED));
        ui.label(summary);
        if stale {
            ui.label(
                RichText::new(
                    "The last action may have changed this status. Check project to update it.",
                )
                .color(MUTED),
            );
        }
        if count == 0 {
            ui.label("No project containers found.");
        } else {
            egui::ScrollArea::vertical()
                .id_salt("compose-status-rows")
                .max_height(160.0)
                .show(ui, |ui| {
                    for container in &status.containers {
                        let state = if container.status.is_empty() {
                            &container.state
                        } else {
                            &container.status
                        };
                        ui.label(format!(
                            "{} · {} · {}",
                            container.service, container.name, state
                        ));
                    }
                });
        }
        if !status.warnings.is_empty() {
            command_output(ui, "compose-status-warnings", &status.warnings);
        }
    });
}

fn show_output(ui: &mut Ui, title: &str, project: &ComposeProject, output: &ComposeOutput) {
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let details = project_details(project, None, output);
        let (text, failed) = match &output.result {
            Ok(text) if text.trim().is_empty() => ("Command completed without output.", false),
            Ok(text) => (text.as_str(), false),
            Err(error) => (error.as_str(), true),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).strong());
            if ui.button("Copy output").clicked() {
                ui.ctx().copy_text(format!("{details}\n{text}"));
            }
        });
        ui.label(RichText::new(details).color(MUTED));
        if failed {
            ui.colored_label(DANGER, "Compose command failed");
            if compose_plugin_missing(text) {
                ui.label(if cfg!(windows) {
                    "Install the Docker Compose plugin in the selected WSL distribution, then try Check project."
                } else {
                    "Install the Docker Compose plugin on this Linux host, then try Check project."
                });
            }
        }
        command_output(ui, title, text);
    });
}

fn compose_plugin_missing(error: &str) -> bool {
    error.lines().any(|line| {
        line.contains("'compose' is not a docker command")
            || line.contains("unknown command: docker compose")
            || line.contains("unknown command \"compose\" for \"docker\"")
    })
}

fn project_details(
    project: &ComposeProject,
    resolved_name: Option<&str>,
    output: &ComposeOutput,
) -> String {
    let name = resolved_name.unwrap_or(project.name());
    let name = if name.is_empty() {
        "Automatic project name"
    } else {
        name
    };
    format!(
        "{} · {} · {}\n{}",
        output.operation.label(),
        name,
        elapsed_label(output.completed_at),
        project.file(),
    )
}

fn command_output(ui: &mut Ui, id: &str, text: &str) {
    egui::ScrollArea::both()
        .id_salt(id)
        .max_height(240.0)
        .show(ui, |ui| {
            ui.monospace(text);
        });
}

fn removal_dialog(
    ui: &Ui,
    target: &str,
    project: &ComposeProject,
    status: &ComposeStatus,
    ready: bool,
    verified: bool,
) -> (bool, bool) {
    let dialog = egui::Modal::new(egui::Id::unique("compose_down"))
        .frame(card())
        .show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.heading("Remove project resources?");
            ui.label(RichText::new(&status.name).strong());
            ui.label(target);
            ui.label(project.file());
            ui.label(format!("Project containers found · {}", status.containers.len()));
            ui.label(format!("Configured services · {}", status.services.len()));
            ui.label(
                "Compose removes the project's containers and networks and keeps named volumes.",
            );
            if !verified {
                ui.colored_label(DANGER, "Compose did not report a valid name for the selected project. Select Cancel and check the project again.");
            }
            ui.horizontal_wrapped(|ui| {
                let cancel = ui.button("Cancel").clicked();
                let confirm = ui
                    .add_enabled(
                        ready && verified,
                        Button::new(RichText::new("Remove project resources").color(WHITE))
                            .fill(DANGER),
                    )
                    .clicked();
                (cancel, confirm)
            })
            .inner
        });
    (dialog.inner.0 || dialog.should_close(), dialog.inner.1)
}

#[cfg(windows)]
mod windows_picker {
    use std::ffi::c_void;

    // OPENFILENAMEW from commdlg.h, with the Windows SDK's x86 packing.
    #[cfg_attr(target_arch = "x86", repr(C, packed(1)))]
    #[cfg_attr(not(target_arch = "x86"), repr(C))]
    struct OpenFileName {
        size: u32,
        owner: *mut c_void,
        instance: *mut c_void,
        filter: *const u16,
        custom_filter: *mut u16,
        max_custom_filter: u32,
        filter_index: u32,
        file: *mut u16,
        max_file: u32,
        file_title: *mut u16,
        max_file_title: u32,
        initial_directory: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        default_extension: *const u16,
        data: isize,
        hook: *mut c_void,
        template: *const u16,
        reserved: *mut c_void,
        reserved_value: u32,
        extended_flags: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(options: *mut OpenFileName) -> i32;
        fn CommDlgExtendedError() -> u32;
    }

    pub(super) fn choose_compose_file() -> Result<Option<String>, String> {
        const FILE_MUST_EXIST: u32 = 0x0000_1000;
        const PATH_MUST_EXIST: u32 = 0x0000_0800;
        const EXPLORER: u32 = 0x0008_0000;
        let mut file = vec![0u16; 32_768];
        let filter: Vec<_> = "YAML files\0*.yaml;*.yml\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title: Vec<_> = "Choose a Compose file on a Windows drive\0"
            .encode_utf16()
            .collect();
        // All fields can be zeroed. The dialog runs synchronously with live, terminated buffers.
        let mut options: OpenFileName = unsafe { std::mem::zeroed() };
        options.size = std::mem::size_of::<OpenFileName>() as u32;
        options.owner = unsafe { GetActiveWindow() };
        options.filter = filter.as_ptr();
        options.filter_index = 1;
        options.file = file.as_mut_ptr();
        options.max_file = file.len() as u32;
        options.title = title.as_ptr();
        options.flags = FILE_MUST_EXIST | PATH_MUST_EXIST | EXPLORER;
        if unsafe { GetOpenFileNameW(&mut options) } == 0 {
            let error = unsafe { CommDlgExtendedError() };
            return if error == 0 {
                Ok(None)
            } else {
                Err(format!(
                    "Could not open the Windows file picker (error {error:#x})."
                ))
            };
        }
        let length = file
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(file.len());
        String::from_utf16(&file[..length])
            .map(Some)
            .map_err(|_| "The selected file path contains unsupported characters.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn active_rdockerd_disables_build_and_keeps_image_only_start_available() {
        let project = ComposeProject::new("/fixture/compose.yaml", "").unwrap();
        let mut form = ComposeForm::default();
        form.restore(Some(&project));
        let context = egui::Context::default();
        context.enable_accesskit();
        let mut frame = context.run_ui(egui::RawInput::default(), |ui| {
            assert!(form.show(ui, true, true, "Fixture socket", None).is_none());
        });
        frame.textures_delta.clear();
        let nodes = frame.platform_output.accesskit_update.unwrap().nodes;
        let disabled = |label| {
            nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
                .1
                .is_disabled()
        };
        assert!(disabled("Build and start"));
        assert!(!disabled("Start services"));
    }

    #[test]
    fn removal_preview_waits_for_status_from_the_current_request() {
        let project = ComposeProject::new("/fixture/compose.yaml", "").unwrap();
        let mut form = ComposeForm::default();
        form.restore(Some(&project));
        let requested_at = SystemTime::UNIX_EPOCH + Duration::from_secs(2);
        form.pending_down = Some(RemovalPreview {
            project: project.clone(),
            requested_at,
        });
        let mut outputs = ComposeOutputs::default();
        let status = |name: &str, completed_at| ComposeOutput {
            operation: ComposeOperation::Status,
            completed_at,
            result: Ok(format!(
                r#"{{"name":"{name}","services":["web"],"containers":[]}}"#
            )),
        };
        let context = egui::Context::default();
        context.enable_accesskit();
        let mut labels = |outputs: &ComposeOutputs, ready| {
            let mut frame = context.run_ui(egui::RawInput::default(), |ui| {
                assert!(
                    form.show(
                        ui,
                        ready,
                        false,
                        "Fixture socket",
                        Some((&project, outputs))
                    )
                    .is_none()
                );
            });
            frame.textures_delta.clear();
            frame
                .platform_output
                .accesskit_update
                .into_iter()
                .flat_map(|update| update.nodes)
                .filter_map(|(_, node)| node.label().or_else(|| node.value()).map(str::to_owned))
                .collect::<Vec<_>>()
        };

        outputs.record(status("previous-name", SystemTime::UNIX_EPOCH));
        assert!(!labels(&outputs, false).contains(&"Remove project resources?".into()));

        outputs.record(status("verified-name", requested_at));
        // Egui sizes each new modal on an invisible frame before showing it.
        labels(&outputs, true);
        let modal = labels(&outputs, true);
        for expected in [
            "Remove project resources?",
            "verified-name",
            "Project containers found · 0",
        ] {
            assert!(
                modal.iter().any(|label| label == expected),
                "missing {expected} in {modal:?}"
            );
        }
    }
}
