//! League of Legends events as stream moments. Riot's Live Client Data API (only during a match, on this PC) gives a
//! snapshot; this turns snapshots into the player's kills, multikills, objectives, escapes, match starts and results,
//! which the server keeps next to chat and alerts for the post-stream highlights.
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    GameStart,
    Kill,
    Double,
    Triple,
    Quadra,
    Penta,
    FirstBlood,
    Ace,
    Dragon,
    DragonStolen,
    Herald,
    Baron,
    BaronStolen,
    Inhib,
    Turret,
    Escape,
    Victory,
    Defeat,
}

/// The player's line at the end of a match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MatchStats {
    pub champion: String,
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moment {
    pub code: Code,
    pub age_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<MatchStats>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Perks {
    /// Six runes, keystone first, then three shards: the order Riot's spectator uses.
    pub ids: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<i64>,
}

/// The player's live line for the game-rank overlay. The server builds the in-game view from the champions, runes and
/// spells (Data Dragon ids) when Riot's spectator has no game (Practice Tool).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveLine {
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
    pub cs: i64,
    pub gold: Option<i64>,
    pub level: Option<i64>,
    pub game_time: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub champion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub allies: Vec<String>,
    pub enemies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perks: Option<Perks>,
    pub spells: Vec<String>,
}

/// An event older than this (seconds of game time) is history, not something to report now.
const MAX_AGE_SEC: f64 = 60.0;

/// "Streamer#EUW" → "streamer".
fn norm(name: &str) -> String {
    name.split('#').next().unwrap_or("").trim().to_lowercase()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn names(p: &Value) -> impl Iterator<Item = String> + '_ {
    ["riotIdGameName", "summonerName", "riotId"].into_iter().map(|k| norm(text(p, k))).filter(|n| !n.is_empty())
}
fn my_name(data: &Value) -> String {
    let p = &data["activePlayer"];
    ["riotIdGameName", "riotId", "summonerName"].iter().find_map(|k| p[*k].as_str()).map(norm).unwrap_or_default()
}
fn me(data: &Value) -> Option<&Value> {
    let name = my_name(data);
    list(&data["allPlayers"]).iter().find(|p| names(p).any(|n| n == name))
}
fn game_time(data: &Value) -> f64 {
    data["gameData"]["gameTime"].as_f64().unwrap_or(0.0)
}
fn score(p: &Value, key: &str) -> i64 {
    p["scores"][key].as_i64().unwrap_or(0)
}

/// The player's champion and KDA right now.
pub fn my_stats(data: &Value) -> Option<MatchStats> {
    let p = me(data)?;
    let champion = p["championName"].as_str().filter(|c| !c.is_empty())?.to_owned();
    Some(MatchStats { champion, kills: score(p, "kills"), deaths: score(p, "deaths"), assists: score(p, "assists") })
}

/// "game_character_displayname_MissFortune" → "MissFortune".
fn champion_id(p: &Value) -> Option<String> {
    let raw = text(p, "rawChampionName");
    let id = raw.strip_prefix("game_character_displayname_").unwrap_or(raw);
    ((1..=30).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| id.to_owned())
}

/// "GeneratedTip_SummonerSpell_SummonerFlash_DisplayName" → "SummonerFlash".
fn spell_id(spell: &Value) -> Option<String> {
    let id = text(spell, "rawDisplayName").split_once("SummonerSpell_")?.1.split_once('_')?.0;
    let name = id.strip_prefix("Summoner")?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| id.to_owned())
}

fn perks(data: &Value) -> Option<Perks> {
    let r = &data["activePlayer"]["fullRunes"];
    let ids: Vec<i64> = [&r["generalRunes"], &r["statRunes"]].into_iter().flat_map(list).filter_map(|x| x["id"].as_i64()).collect();
    (!ids.is_empty()).then(|| Perks { ids, style: r["primaryRuneTree"]["id"].as_i64(), sub: r["secondaryRuneTree"]["id"].as_i64() })
}

pub fn live_line(data: &Value) -> Option<LiveLine> {
    let p = me(data)?;
    let active = &data["activePlayer"];
    let team = text(p, "team");
    let champions = |mine: bool| {
        let players = list(&data["allPlayers"]).iter().filter(|x| (text(x, "team") == team) == mine && (mine || !text(x, "team").is_empty()));
        players.filter_map(champion_id).take(5).collect()
    };
    Some(LiveLine {
        kills: score(p, "kills"),
        deaths: score(p, "deaths"),
        assists: score(p, "assists"),
        cs: score(p, "creepScore"),
        gold: active["currentGold"].as_f64().map(|g| g.round() as i64),
        level: active["level"].as_i64().or_else(|| p["level"].as_i64()),
        game_time: game_time(data).round() as i64,
        champion: champion_id(p),
        mode: data["gameData"]["gameMode"].as_str().map(|m| m.chars().take(20).collect()),
        allies: champions(true),
        enemies: champions(false),
        perks: perks(data),
        spells: ["summonerSpellOne", "summonerSpellTwo"].iter().filter_map(|k| spell_id(&p["summonerSpells"][*k])).collect(),
    })
}

/// New moments in a snapshot. Marks every event it looks at as seen, so a snapshot taken mid-game (the app started
/// late) reports nothing old.
pub fn moments(data: &Value, seen: &mut HashSet<i64>) -> Vec<Moment> {
    let mine = my_name(data);
    let players = list(&data["allPlayers"]);
    let teams: HashMap<String, &str> = players.iter().filter(|p| !text(p, "team").is_empty()).flat_map(|p| names(p).map(move |n| (n, text(p, "team")))).collect();
    let my_team = teams.get(&mine).copied();
    let now = game_time(data);

    let mut out = Vec::new();
    for e in list(&data["events"]["Events"]) {
        if !seen.insert(e["EventID"].as_i64().unwrap_or(-1)) {
            continue;
        }
        let age = (now - e["EventTime"].as_f64().unwrap_or(0.0)).max(0.0);
        if age > MAX_AGE_SEC || mine.is_empty() {
            continue;
        }
        let killer = norm(text(e, "KillerName"));
        let i_did = killer == mine;
        let we_did = my_team.is_some() && teams.get(&killer).copied() == my_team;
        let stolen = text(e, "Stolen") == "True";
        let code = match text(e, "EventName") {
            "ChampionKill" if i_did => Code::Kill,
            "Multikill" if i_did => match e["KillStreak"].as_i64() {
                Some(2) => Code::Double,
                Some(3) => Code::Triple,
                Some(4) => Code::Quadra,
                Some(5) => Code::Penta,
                _ => continue,
            },
            "FirstBlood" if norm(text(e, "Recipient")) == mine => Code::FirstBlood,
            "Ace" if my_team.is_some_and(|t| t == text(e, "AcingTeam")) => Code::Ace,
            "DragonKill" if we_did => [Code::Dragon, Code::DragonStolen][usize::from(stolen)],
            "BaronKill" if we_did => [Code::Baron, Code::BaronStolen][usize::from(stolen)],
            "HeraldKill" if we_did => Code::Herald,
            "InhibKilled" if we_did => Code::Inhib,
            "TurretKilled" if we_did => Code::Turret,
            "GameEnd" if text(e, "Result") == "Win" => Code::Victory,
            "GameEnd" => Code::Defeat,
            _ => continue,
        };
        let stats = matches!(code, Code::Victory | Code::Defeat).then(|| my_stats(data)).flatten();
        out.push(Moment { code, age_ms: (age * 1000.0).round() as u64, stats });
    }
    out
}

/// Health share under which a fight counts as nearly lost, and back above which the player is out of it.
const LOW_HP: f64 = 0.15;
const SAFE_HP: f64 = 0.3;
/// Still alive this long after dropping low = an escape (not a death a poll later).
const ESCAPE_SEC: f64 = 6.0;

/// Follows the player's health and spots escapes: nearly dead, then alive and recovering.
#[derive(Default)]
struct EscapeTracker {
    low_at: Option<f64>,
}

impl EscapeTracker {
    /// How long ago (game seconds) the escape that has just completed began.
    fn step(&mut self, data: &Value) -> Option<f64> {
        let health = &data["activePlayer"]["championStats"];
        let hp = health["currentHealth"].as_f64().unwrap_or(0.0);
        let max = health["maxHealth"].as_f64().unwrap_or(0.0);
        if max <= 0.0 || hp <= 0.0 || me(data).is_some_and(|p| p["isDead"] == true) {
            self.low_at = None; // died (or no data): not an escape
            return None;
        }
        let Some(low_at) = self.low_at else {
            self.low_at = (hp / max < LOW_HP).then(|| game_time(data));
            return None;
        };
        let age = game_time(data) - low_at;
        (age >= ESCAPE_SEC && hp / max >= SAFE_HP).then(|| {
            self.low_at = None;
            age
        })
    }
}

/// How often the live line goes to Trigglow (the overlay doesn't need every poll).
const LIVE_LINE_MS: u64 = 5000;

/// One match after another: feed it each snapshot (None = no match running).
#[derive(Default)]
pub struct Tracker {
    seen: HashSet<i64>,
    last_time: Option<f64>,
    escapes: EscapeTracker,
    live_at: Option<u64>,
}

impl Tracker {
    pub fn step(&mut self, data: Option<&Value>, now_ms: u64) -> (Vec<Moment>, Option<LiveLine>) {
        let Some(data) = data else {
            self.last_time = None;
            return Default::default();
        };
        let t = game_time(data);
        let mut out = Vec::new();
        if self.last_time.is_none_or(|last| t < last) {
            // A new match (event ids restart at 0), or the app opened mid-match: it started `t` seconds ago either way.
            self.seen.clear();
            self.escapes = EscapeTracker::default();
            out.push(Moment { code: Code::GameStart, age_ms: (t * 1000.0).round() as u64, stats: None });
        }
        self.last_time = Some(t);
        out.extend(moments(data, &mut self.seen));
        out.extend(self.escapes.step(data).map(|age| Moment { code: Code::Escape, age_ms: (age * 1000.0).round() as u64, stats: None }));
        let due = self.live_at.is_none_or(|at| now_ms.saturating_sub(at) >= LIVE_LINE_MS);
        let line = due.then(|| live_line(data)).flatten();
        if line.is_some() {
            self.live_at = Some(now_ms);
        }
        (out, line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn game(events: Value, time: f64) -> Value {
        json!({
            "activePlayer": { "riotId": "Streamer#EUW" },
            "allPlayers": [
                { "riotIdGameName": "Streamer", "riotId": "Streamer#EUW", "team": "ORDER" },
                { "riotIdGameName": "Mate", "riotId": "Mate#EUW", "team": "ORDER" },
                { "riotIdGameName": "Enemy", "riotId": "Enemy#EUW", "team": "CHAOS" },
            ],
            "events": { "Events": events },
            "gameData": { "gameTime": time },
        })
    }
    fn codes(m: &[Moment]) -> Vec<Code> {
        m.iter().map(|m| m.code).collect()
    }

    #[test]
    fn reports_the_player_and_their_team_not_the_enemy() {
        let events = json!([
            { "EventID": 0, "EventName": "GameStart", "EventTime": 0 },
            { "EventID": 1, "EventName": "ChampionKill", "EventTime": 600, "KillerName": "Streamer" },
            { "EventID": 2, "EventName": "Multikill", "EventTime": 601, "KillerName": "Streamer", "KillStreak": 5 },
            { "EventID": 3, "EventName": "ChampionKill", "EventTime": 602, "KillerName": "Enemy" },
            { "EventID": 4, "EventName": "BaronKill", "EventTime": 605, "KillerName": "Mate", "Stolen": "True" },
            { "EventID": 5, "EventName": "DragonKill", "EventTime": 606, "KillerName": "Enemy", "Stolen": "False" },
            { "EventID": 6, "EventName": "Ace", "EventTime": 607, "AcingTeam": "ORDER" },
            { "EventID": 7, "EventName": "GameEnd", "EventTime": 610, "Result": "Win" },
        ]);
        let got = moments(&game(events, 610.0), &mut HashSet::new());
        assert_eq!(codes(&got), [Code::Kill, Code::Penta, Code::BaronStolen, Code::Ace, Code::Victory]);
        assert_eq!(got[0].age_ms, 10_000);
        assert_eq!(serde_json::to_value(&got[2]).unwrap(), json!({ "code": "baron_stolen", "ageMs": 5000 }));
    }

    #[test]
    fn each_event_once_and_a_late_snapshot_skips_old_history() {
        let kill = |id: i64, at: i64| json!({ "EventID": id, "EventName": "ChampionKill", "EventTime": at, "KillerName": "Streamer" });
        let data = game(json!([kill(1, 100), kill(2, 990)]), 1000.0);
        let mut seen = HashSet::new();
        assert_eq!(codes(&moments(&data, &mut seen)), [Code::Kill]);
        assert!(moments(&data, &mut seen).is_empty());
    }

    #[test]
    fn the_result_carries_the_champion_and_kda() {
        let mut data = game(json!([{ "EventID": 9, "EventName": "GameEnd", "EventTime": 1500, "Result": "Lose" }]), 1500.0);
        data["allPlayers"][0]["championName"] = json!("Ahri");
        data["allPlayers"][0]["scores"] = json!({ "kills": 8, "deaths": 2, "assists": 10 });
        let stats = Some(MatchStats { champion: "Ahri".into(), kills: 8, deaths: 2, assists: 10 });
        assert_eq!(moments(&data, &mut HashSet::new()), [Moment { code: Code::Defeat, age_ms: 0, stats }]);
    }

    #[test]
    fn an_escape_is_nearly_dead_then_recovering_and_dying_is_not_one() {
        let snap = |t: f64, hp: i64, dead: bool| {
            json!({
                "activePlayer": { "riotId": "Streamer#EUW", "championStats": { "currentHealth": hp, "maxHealth": 1000 } },
                "allPlayers": [{ "riotIdGameName": "Streamer", "team": "ORDER", "isDead": dead }],
                "gameData": { "gameTime": t },
            })
        };
        let mut tr = EscapeTracker::default();
        let steps = [(100.0, 900, false), (102.0, 100, false), (104.0, 120, false), (110.0, 400, false), (120.0, 80, false), (122.0, 0, true), (140.0, 500, false)];
        let got: Vec<_> = steps.iter().map(|&(t, hp, dead)| tr.step(&snap(t, hp, dead))).collect();
        assert_eq!(got, [None, None, None, Some(8.0), None, None, None]);
    }

    #[test]
    fn the_live_line_has_kda_cs_gold_level_runes_and_spells() {
        let data = json!({
            "activePlayer": { "riotIdGameName": "Me", "currentGold": 812.6, "level": 11, "fullRunes": {
                "generalRunes": [{ "id": 8010 }, { "id": 9111 }], "statRunes": [{ "id": 5005 }],
                "primaryRuneTree": { "id": 8000 }, "secondaryRuneTree": { "id": 8400 },
            } },
            "allPlayers": [
                { "riotIdGameName": "Other", "team": "CHAOS", "rawChampionName": "game_character_displayname_Lux" },
                { "riotIdGameName": "Me", "team": "ORDER", "rawChampionName": "game_character_displayname_Ahri",
                  "scores": { "kills": 7, "deaths": 2, "assists": 5, "creepScore": 148 },
                  "summonerSpells": {
                    "summonerSpellOne": { "rawDisplayName": "GeneratedTip_SummonerSpell_SummonerFlash_DisplayName" },
                    "summonerSpellTwo": { "rawDisplayName": "GeneratedTip_SummonerSpell_SummonerTeleport_DisplayName" },
                  } },
            ],
            "gameData": { "gameTime": 754.4, "gameMode": "PRACTICETOOL" },
        });
        assert_eq!(
            serde_json::to_value(live_line(&data)).unwrap(),
            json!({
                "kills": 7, "deaths": 2, "assists": 5, "cs": 148, "gold": 813, "level": 11, "gameTime": 754, "champion": "Ahri", "mode": "PRACTICETOOL",
                "allies": ["Ahri"], "enemies": ["Lux"], "perks": { "ids": [8010, 9111, 5005], "style": 8000, "sub": 8400 }, "spells": ["SummonerFlash", "SummonerTeleport"],
            })
        );
        assert_eq!(live_line(&json!({ "allPlayers": [] })), None);
    }

    #[test]
    fn a_new_match_starts_again_and_the_live_line_waits() {
        let mut t = Tracker::default();
        let kill = json!([{ "EventID": 1, "EventName": "ChampionKill", "EventTime": 5, "KillerName": "Streamer" }]);
        let (m, line) = t.step(Some(&game(kill.clone(), 10.0)), 0);
        assert_eq!((codes(&m), line.is_some()), (vec![Code::GameStart, Code::Kill], true));
        let (m, line) = t.step(Some(&game(kill.clone(), 12.0)), 2000);
        assert_eq!((codes(&m), line.is_some()), (vec![], false));
        t.step(None, 4000);
        assert_eq!(codes(&t.step(Some(&game(kill, 14.0)), 6000).0), [Code::GameStart, Code::Kill]);
    }
}
