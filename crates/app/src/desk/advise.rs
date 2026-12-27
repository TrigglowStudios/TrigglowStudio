//! Finding the best settings for this computer and connection, as OBS's wizard does.
use super::*;
use serde_json::json;
use studio_core::studio::advice::{self, Picture};
use studio_engine::Trial;

#[derive(Default)]
pub enum Advice {
    #[default]
    None,
    Working,
    Failed,
    Ready(Advised),
    Applied,
}
#[derive(Clone, Copy)]
pub struct Advised {
    pub picture: Picture,
    pub kbps: u32,
    pub encoder: &'static str,
    /// Or only supposed: just Twitch lets the connection be tried without going live.
    pub measured: bool,
}

type Here = WeakEntity<Desk>;
async fn wait(ms: u64, cx: &AsyncApp) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

impl Desk {
    pub fn trying(&self) -> bool {
        matches!(self.advice, Advice::Working)
    }
    pub fn advise(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.engine.is_none() {
            return;
        }
        self.advice = Advice::Working;
        cx.notify();
        let (studio, target) = (self.studio.clone(), self.settings.target.clone());
        let platform = match target.strip_prefix("key:") {
            Some(id) => studio.stream_keys().into_iter().find(|k| k.id == id).map_or("custom", |k| k.platform).to_owned(),
            None => target.trim_start_matches("account:").to_owned(),
        };
        let asked = (platform == "twitch").then(|| tokio::spawn(async move { studio.stream_target().await }));
        cx.spawn(async move |this: Here, cx: &mut AsyncApp| {
            let line = match asked {
                Some(asked) => asked.await.ok().and_then(Result::ok),
                None => None,
            };
            let found = find(&this, line, advice::aim(&platform), cx).await;
            end(&this, cx).await;
            let _ = this.update(cx, |d, cx| {
                d.advice = found.map_or(Advice::Failed, Advice::Ready);
                if let Some(engine) = &mut d.engine {
                    d.later = !engine.set_settings(&d.settings);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn take_advice(&mut self, cx: &mut Context<Self>) {
        let Advice::Ready(a) = self.advice else { return };
        // On its own it takes that encoder, and a better one if it comes.
        self.set(&json!({ "output": a.picture.output, "fps": a.picture.fps, "bitrate": a.kbps, "encoder": "auto" }), cx);
        self.advice = Advice::Applied;
    }
}

/// None: it couldn't be tried, or the editor is gone.
async fn find(this: &Here, line: Option<(String, String)>, aim: u32, cx: &mut AsyncApp) -> Option<Advised> {
    // The replay of the clips makes way.
    while this
        .update(cx, |d, _| {
            d.engine.as_mut().is_some_and(|e| {
                let on = e.active(Out::Replay);
                if on {
                    e.stop(Out::Replay);
                }
                on
            })
        })
        .ok()?
    {
        wait(200, cx).await;
    }
    let measured = match &line {
        Some((server, key)) => Some(measure(this, server, &advice::unseen(key), aim, cx).await?),
        None => None,
    };
    let kbps = measured.unwrap_or(aim);
    let (encoder, canvas) = this.update(cx, |d, _| (d.engine.as_ref().and_then(|e| e.encoders().first().copied()).unwrap_or("obs_x264"), d.canvas())).ok()?;
    let cores = (encoder == "obs_x264").then(|| std::thread::available_parallelism().map_or(1, usize::from));
    let pictures = advice::pictures(canvas, kbps, cores);
    let mut best = *pictures.last()?;
    if cores.is_none() {
        best = pictures[0]; // a graphics card manages
    } else {
        for p in &pictures[..pictures.len() - 1] {
            if manages(this, *p, kbps, cx).await? {
                best = *p;
                break;
            }
        }
    }
    Some(Advised { picture: best, kbps: advice::bitrate(best, kbps), encoder, measured: measured.is_some() })
}

async fn trial(this: &Here, cx: &mut AsyncApp) -> Option<Trial> {
    this.update(cx, |d, _| d.engine.as_ref()?.trial()).ok()?
}
async fn end(this: &Here, cx: &mut AsyncApp) {
    for _ in 0..50 {
        if this.update(cx, |d, _| d.engine.as_mut().is_none_or(Engine::end_trial)).unwrap_or(true) {
            break;
        }
        wait(100, cx).await;
    }
}

/// The kbps that the connection holds.
async fn measure(this: &Here, server: &str, key: &str, aim: u32, cx: &mut AsyncApp) -> Option<u32> {
    this.update(cx, |d, _| d.engine.as_mut()?.try_line(server, key, aim).map_err(|e| eprintln!("[advice] {e}")).ok()).ok()??;
    let mut tries = 0;
    while !trial(this, cx).await?.up {
        tries += 1;
        if tries > 100 {
            return None;
        }
        wait(100, cx).await;
    }
    // The first seconds only fill what is on the way.
    wait(2500, cx).await;
    let (from, since) = (trial(this, cx).await?, Instant::now());
    wait(10_000, cx).await;
    let to = trial(this, cx).await?;
    let kbps = to.bytes.saturating_sub(from.bytes) as f64 * 8. / 1000. / since.elapsed().as_secs_f64();
    end(this, cx).await;
    Some(advice::holds(aim, kbps as u32, to.dropped))
}

/// Whether the processor keeps up with that picture, on top of what it is doing now.
async fn manages(this: &Here, p: Picture, kbps: u32, cx: &mut AsyncApp) -> Option<bool> {
    let begun = this.update(cx, |d, _| {
        let (mut to, engine) = (d.settings.clone(), d.engine.as_mut()?);
        to.update(&json!({ "output": p.output, "fps": p.fps }));
        engine.set_settings(&to);
        engine.try_processor(advice::bitrate(p, kbps)).map_err(|e| eprintln!("[advice] {e}")).ok()
    });
    begun.ok()??;
    // Not what it costs to begin.
    wait(1000, cx).await;
    let from = trial(this, cx).await?;
    wait(5000, cx).await;
    let to = trial(this, cx).await?;
    end(this, cx).await;
    Some(to.skipped.saturating_sub(from.skipped) <= 10)
}
