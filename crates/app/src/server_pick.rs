//! Trigglow's own people can take the app to the develop servers, each with a session and settings of its own. What was
//! chosen is kept with production's things, and it counts from the next start.
use crate::shell::Shell;
use crate::ui::link;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use std::path::PathBuf;

fn file() -> PathBuf {
    crate::config_dir().join("Trigglow Studio/server.json")
}
/// Whether develop was chosen here.
pub fn picked_dev() -> bool {
    let kept = std::fs::read_to_string(file()).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&kept).is_ok_and(|v| v["server"] == "dev")
}

impl Shell {
    fn pick_server(&mut self, dev: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = serde_json::json!({ "server": if dev { "dev" } else { "prod" } }).to_string();
        let kept = std::fs::create_dir_all(file().parent().unwrap_or(&file())).and_then(|()| std::fs::write(file(), text));
        match kept {
            Ok(()) => self.restart_with(Vec::new(), window, cx),
            Err(e) => eprintln!("[server] {e}"),
        }
    }

    pub fn server_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (dev, live) = (crate::on_dev(), self.desk.as_ref().is_some_and(|d| d.read(cx).busy()));
        let one = |id: &'static str, to: bool, name: &str| {
            let it = option(id, dev == to, self.t(name), None);
            if dev == to || live { it } else { it.on_click(cx.listener(move |s, _, window, cx| s.pick_server(to, window, cx))) }
        };
        let both = [one("prod", false, "menu.serverProd"), one("dev", true, "menu.serverDev")];
        (self.state.admin || picked_dev()).then(|| card().child(heading(self.t("menu.server"))).child(div().flex().gap(px(10.)).mt(px(10.)).children(both)))
    }
    /// The way back, for who hasn't signed in there.
    pub fn back_to_production(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        picked_dev().then(|| link("production").child(self.t("menu.serverProd")).on_click(cx.listener(|s, _, window, cx| s.pick_server(false, window, cx))))
    }
}
