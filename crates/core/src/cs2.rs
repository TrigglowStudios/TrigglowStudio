//! Counter-Strike 2 Game State Integration: CS2 posts its state to the app's local server (POST /cs2-gsi) through the
//! cfg this module writes. One line of it goes to the game-rank overlay while live.
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Map {
    pub mode: String,
    pub name: String,
    pub phase: String,
    pub round: f64,
    pub ct: f64,
    pub t: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Round {
    pub phase: String,
    pub win_team: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stats {
    pub kills: f64,
    pub assists: f64,
    pub deaths: f64,
    pub mvps: f64,
    pub score: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub health: f64,
    pub armor: f64,
    pub money: f64,
    pub round_kills: f64,
    pub round_kill_hs: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub steamid: String,
    pub map: Map,
    /// "CT" or "T".
    pub team: Option<String>,
    pub round: Round,
    pub stats: Stats,
    pub state: State,
    /// Active weapon ("weapon_ak47"); empty when none.
    pub weapon: String,
}

/// The streamer's own state; None when spectating, in the menu or when the payload is junk.
pub fn line(p: &Value) -> Option<Line> {
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    let text = |v: &Value| v.as_str().unwrap_or("").chars().take(64).collect::<String>();
    let team = |v: &Value| v.as_str().filter(|t| ["CT", "T"].contains(t)).map(str::to_owned);
    let player = &p["player"];
    let steamid = text(&p["provider"]["steamid"]);
    if steamid.is_empty() || text(&player["steamid"]) != steamid {
        return None;
    }
    let (map, round, stats, state) = (&p["map"], &p["round"], &player["match_stats"], &player["state"]);
    let weapon = player["weapons"].as_object().and_then(|w| w.values().find(|w| w["state"] == "active")).map(|w| text(&w["name"]));
    Some(Line {
        steamid,
        map: Map {
            mode: text(&map["mode"]),
            name: text(&map["name"]),
            phase: text(&map["phase"]),
            round: num(&map["round"]),
            ct: num(&map["team_ct"]["score"]),
            t: num(&map["team_t"]["score"]),
        },
        team: team(&player["team"]),
        round: Round { phase: text(&round["phase"]), win_team: team(&round["win_team"]) },
        stats: Stats { kills: num(&stats["kills"]), assists: num(&stats["assists"]), deaths: num(&stats["deaths"]), mvps: num(&stats["mvps"]), score: num(&stats["score"]) },
        state: State {
            health: num(&state["health"]),
            armor: num(&state["armor"]),
            money: num(&state["money"]),
            round_kills: num(&state["round_kills"]),
            round_kill_hs: num(&state["round_killhs"]),
        },
        weapon: weapon.unwrap_or_default(),
    })
}

const LIVE_LINE_MS: u64 = 5000;

/// Which pushes to send on: a meaningful change at once, otherwise at most one every 5 s. Only call it while live.
#[derive(Default)]
pub struct Forwarder {
    last: Option<(Line, u64)>,
}

impl Forwarder {
    pub fn push(&mut self, payload: &Value, now: u64) -> Option<Line> {
        let line = line(payload)?;
        let same = |a: &Line, b: &Line| {
            let score = |l: &Line| Stats { score: 0.0, ..l.stats.clone() };
            let map = |l: &Line| (l.map.phase.clone(), l.map.round, l.map.ct, l.map.t);
            map(a) == map(b) && score(a) == score(b) && a.state.round_kills == b.state.round_kills && (a.state.health > 0.0) == (b.state.health > 0.0)
        };
        if self.last.as_ref().is_some_and(|(last, at)| same(last, &line) && now.saturating_sub(*at) < LIVE_LINE_MS) {
            return None;
        }
        self.last = Some((line.clone(), now));
        Some(line)
    }
}

pub const GSI_CFG_NAME: &str = "gamestate_integration_trigglow.cfg";

pub fn gsi_cfg(port: u16, token: &str) -> String {
    format!(
        r#""Trigglow"
{{
  "uri" "http://127.0.0.1:{port}/cs2-gsi"
  "timeout" "5.0"
  "buffer" "0.1"
  "throttle" "0.5"
  "heartbeat" "10.0"
  "auth"
  {{
    "token" "{token}"
  }}
  "data"
  {{
    "provider" "1"
    "map" "1"
    "round" "1"
    "player_id" "1"
    "player_state" "1"
    "player_match_stats" "1"
    "player_weapons" "1"
  }}
}}
"#
    )
}

/// The quoted strings of a Valve key-values file, unescaped, with `{` and `}` as their own entries.
fn vdf_tokens(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = vdf.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => out.push(c.to_string()),
            '"' => {
                let mut s = String::from("\"");
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    s.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
                }
                out.push(s);
            }
            _ => {}
        }
    }
    out
}

/// Library paths from Steam's libraryfolders.vdf, the one holding app 730 (CS2) first.
pub fn steam_libraries(vdf: &str) -> Vec<String> {
    let mut libs: Vec<(String, bool)> = Vec::new();
    let mut in_apps = false;
    let tokens = vdf_tokens(vdf);
    for (i, t) in tokens.iter().enumerate() {
        match t.as_str() {
            "\"path" if !in_apps => libs.extend(tokens.get(i + 1).and_then(|p| p.strip_prefix('"')).map(|p| (p.to_owned(), false))),
            "\"apps" => in_apps = true,
            "}" => in_apps = false,
            "\"730" if in_apps => {
                if let Some(lib) = libs.last_mut() {
                    lib.1 = true;
                }
            }
            _ => {}
        }
    }
    libs.sort_by_key(|(_, cs2)| !cs2);
    libs.into_iter().map(|(path, _)| path).collect()
}

/// CS2's cfg folder, looking through every Steam library.
pub fn cfg_dir(steam: &Path) -> Option<PathBuf> {
    let vdf = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    let libs = steam_libraries(&vdf).into_iter().map(PathBuf::from).chain([steam.to_owned()]);
    let sub: PathBuf = ["steamapps", "common", "Counter-Strike Global Offensive", "game", "csgo", "cfg"].iter().collect();
    libs.map(|l| l.join(&sub)).find(|d| d.is_dir())
}

/// Writes the cfg when missing or different; true if it did. CS2 reads it on start: a running game needs a restart.
pub fn install_gsi(steam: &Path, port: u16, token: &str) -> std::io::Result<bool> {
    let Some(dir) = cfg_dir(steam) else { return Ok(false) };
    let (file, want) = (dir.join(GSI_CFG_NAME), gsi_cfg(port, token));
    if std::fs::read_to_string(&file).is_ok_and(|have| have == want) {
        return Ok(false);
    }
    std::fs::write(file, want).map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload() -> Value {
        json!({
            "provider": { "name": "Counter-Strike: Global Offensive", "appid": 730, "steamid": "765611" },
            "map": { "mode": "competitive", "name": "de_mirage", "phase": "live", "round": 7, "team_ct": { "score": 4 }, "team_t": { "score": 3 } },
            "round": { "phase": "over", "win_team": "CT" },
            "player": {
                "steamid": "765611", "team": "CT",
                "match_stats": { "kills": 9, "assists": 2, "deaths": 5, "mvps": 1, "score": 22 },
                "state": { "health": 100, "armor": 50, "money": 3400, "round_kills": 2, "round_killhs": 1 },
                "weapons": { "weapon_0": { "name": "weapon_knife", "state": "holstered" }, "weapon_1": { "name": "weapon_ak47", "state": "active" } },
            },
            "auth": { "token": "x" },
        })
    }

    #[test]
    fn reduces_a_payload_to_the_live_line() {
        let got = serde_json::to_string(&line(&payload())).unwrap().replace(".0", "");
        assert_eq!(
            serde_json::from_str::<Value>(&got).unwrap(),
            json!({
                "steamid": "765611",
                "map": { "mode": "competitive", "name": "de_mirage", "phase": "live", "round": 7, "ct": 4, "t": 3 },
                "team": "CT",
                "round": { "phase": "over", "winTeam": "CT" },
                "stats": { "kills": 9, "assists": 2, "deaths": 5, "mvps": 1, "score": 22 },
                "state": { "health": 100, "armor": 50, "money": 3400, "roundKills": 2, "roundKillHs": 1 },
                "weapon": "weapon_ak47",
            })
        );
    }

    #[test]
    fn nothing_while_spectating_in_the_menu_or_for_junk() {
        let mut other = payload();
        other["player"]["steamid"] = json!("999");
        for p in [other, json!({ "provider": { "steamid": "765611" } }), json!(null), json!("nope")] {
            assert_eq!(line(&p), None);
        }
        let l = line(&json!({ "provider": { "steamid": "1" }, "player": { "steamid": "1", "team": "X", "state": { "health": "a" } } })).unwrap();
        assert_eq!((l.team, l.round.win_team, l.map.name.as_str(), l.state.health, l.stats.kills), (None, None, "", 0.0, 0.0));
    }

    #[test]
    fn sends_changes_at_once_and_repeats_every_five_seconds() {
        let mut f = Forwarder::default();
        let mut ten = payload();
        ten["player"]["match_stats"]["kills"] = json!(10);
        let mut poorer = ten.clone();
        poorer["player"]["state"]["money"] = json!(100);
        let sent: Vec<bool> = [(payload(), 0), (payload(), 1000), (ten.clone(), 1000), (poorer, 2000), (ten, 6500)].iter().map(|(p, now)| f.push(p, *now).is_some()).collect();
        assert_eq!(sent, [true, false, true, false, true]);
    }

    #[test]
    fn finds_the_library_holding_cs2_and_writes_the_cfg_once() {
        // Steam escapes backslashes in the vdf.
        let vdf = r#""libraryfolders"
{
  "0" { "path" "C:\\Program Files (x86)\\Steam" "apps" { "228980" "1" } }
  "1" { "path" "D:\\SteamLibrary" "apps" { "730" "123" "440" "1" } }
}"#;
        assert_eq!(steam_libraries(vdf), [r"D:\SteamLibrary", r"C:\Program Files (x86)\Steam"]);

        let steam = std::env::temp_dir().join(format!("trigglow-cs2-{}", std::process::id()));
        assert!(!install_gsi(&steam, 45455, "abc").unwrap()); // CS2 isn't there
        let dir = steam.join("steamapps/common/Counter-Strike Global Offensive/game/csgo/cfg");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(install_gsi(&steam, 45455, "abc").unwrap());
        assert!(!install_gsi(&steam, 45455, "abc").unwrap());
        let cfg = std::fs::read_to_string(dir.join(GSI_CFG_NAME)).unwrap();
        assert!(cfg.contains(r#""uri" "http://127.0.0.1:45455/cs2-gsi""#) && cfg.contains(r#""token" "abc""#));
        std::fs::remove_dir_all(steam).unwrap();
    }
}
