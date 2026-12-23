//! A server's token goes to no other host: the checks of the page in a browser, with a second
//! host which takes any header (`/open/`) and tells what it was asked.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;
use voxstrata_devhost::{LOCKED_TOKEN, Served};

use super::{
    DOUBLE_CLICK_MS, GENERATION, axi, centre, eval, open, point, rect, reload, settled, wait_for,
    write_slide,
};

/// The slide the checks read from the other host: named as the slide of the geometry's frame,
/// in a folder of its own.
const SLIDE: &str = "elsewhere/mouse_apap_281mg_m1_he.zarr";

/// What `host` was asked from now until it was asked for something with `part` in its path
/// (without which a check would prove nothing) and a moment longer; an error where a request
/// carries a token, or asks whether it may (a preflight naming `Authorization`).
pub fn never_given_a_token(host: &Served, part: &str, what: &str) -> Result<(), String> {
    let mut requests: Vec<String> = Vec::new();
    let start = Instant::now();
    let line = |r: &String| r.lines().next().unwrap_or_default().to_owned();
    while !requests.iter().any(|r| line(r).contains(part)) {
        if start.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "{what}: the other host was never asked for {part}: {:?}",
                requests.iter().map(line).collect::<Vec<_>>()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
        requests.extend(host.asked.try_iter());
    }
    std::thread::sleep(Duration::from_secs(2));
    requests.extend(host.asked.try_iter());
    for request in &requests {
        if request.to_ascii_lowercase().contains("authorization") || request.contains(LOCKED_TOKEN)
        {
            return Err(format!(
                "{what}: the other host was sent the token, or asked whether it may be:\n{request}"
            ));
        }
    }
    Ok(())
}

/// Write the slide the checks read from the other host under `out`; its path there.
pub fn slide_elsewhere(out: &Path) -> Result<&'static str, String> {
    std::fs::create_dir_all(out.join("elsewhere")).map_err(|e| e.to_string())?;
    write_slide("marked.zarr", &out.join(SLIDE))?;
    Ok(SLIDE)
}

/// Forget what `host` was asked so far.
pub fn forget(host: &Served) {
    for _ in host.asked.try_iter() {}
}

/// The page's token must still open its own server: the locked store is drawn.
fn drawn(s: &Value) -> bool {
    s["geometry"].is_string() && settled(s)
}

/// a_token_goes_to_no_other_host: with the token of the page's own host (`#token=`, its store
/// under `/locked/`), a slide the link names on another host, a store typed into the form, a
/// store a server's list points to on another host and a store its host redirects to another
/// host are all read without the token; the store of the token's own host still opens with it.
pub fn goes_to_no_other_host(base: &str, out: &Path) -> Result<(), String> {
    super::link_geometries(out)?;
    slide_elsewhere(out)?;
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let elsewhere = format!("http://127.0.0.1:{}/open/", other.port);

    // a link: the store is the token's, the slide is on another host
    let what = "a link's slide on another host";
    open(&format!(
        "{base}?store={base}locked/geometry-slide-field.zarr&slide={elsewhere}{SLIDE}#token={LOCKED_TOKEN}"
    ))?;
    let s = wait_for(
        "the locked store of the link",
        Duration::from_secs(120),
        drawn,
    )?;
    never_given_a_token(&other, SLIDE, what)?;
    let s = wait_for(
        "the slide of the other host",
        Duration::from_secs(120),
        |s| s["slide"].is_object() && settled(s),
    )
    .map_err(|why| format!("{what}: it should still be read, without the token: {why}; {s}"))?;
    let _ = s;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-token-other-host.png").to_string_lossy(),
    ]);
    // reloaded: the tab's token is still that of its own server only
    forget(&other);
    reload(drawn)?;
    never_given_a_token(&other, SLIDE, "a reload of that link")?;
    let kept = eval("() => history.state && history.state.tokenFor")?;
    if kept.as_str() != Some(base) {
        return Err(format!(
            "the tab should keep the token for its server {base}: {kept}"
        ));
    }

    // an address typed: the token is that of the link's server (which answers as none, so the
    // form shows), the store typed is on another host
    let what = "a store typed into the form";
    forget(&other);
    open(&format!("{base}?server={base}#token={LOCKED_TOKEN}"))?;
    let s = wait_for("the form shows", Duration::from_secs(60), |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    let (x, y) = centre(rect(&s["address_field"]).ok_or("no field")?);
    point(x, y, true)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", &format!("{elsewhere}geometry-cube-quad.zarr")])?;
    axi(&["press", "Enter"])?;
    never_given_a_token(&other, "geometry-cube-quad.zarr", what)?;
    wait_for("the store typed opens", Duration::from_secs(120), drawn)
        .map_err(|why| format!("{what}: it should open, without the token: {why}"))?;

    // a server's list which points to another host
    let what = "a store a server's list points to on another host";
    let pointing = out.join("pointing");
    std::fs::create_dir_all(pointing.join("api")).map_err(|e| e.to_string())?;
    std::fs::write(
        pointing.join("api.json"),
        r#"{"type":"info","format":"serve-1","voxstrata":"0.3.0","formats":["geometry/1"],"runs":false,"max_runs":0}"#,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        pointing.join("api/events.events"),
        format!(
            "data: {{\"type\":\"store\",\"path\":\"cube\",\"format\":\"geometry/1\",\"written\":0,\"times\":0,\"state\":\"done\",\"generation\":\"{GENERATION}\",\"href\":\"{elsewhere}geometry-cube-quad.zarr\"}}\n\n"
        ),
    )
    .map_err(|e| e.to_string())?;
    forget(&other);
    open(&format!(
        "{base}?server={base}locked/pointing/#token={LOCKED_TOKEN}"
    ))?;
    let s = wait_for("the server's list", Duration::from_secs(60), |s| {
        s["connected"] == true && s["server_stores"][0]["rect"].is_array() && settled(s)
    })?;
    let (x, y) = centre(rect(&s["server_stores"][0]["rect"]).ok_or("no store's name")?);
    point(x, y, true)?;
    never_given_a_token(&other, "geometry-cube-quad.zarr", what)?;
    wait_for(
        "the store of the list opens",
        Duration::from_secs(120),
        drawn,
    )
    .map_err(|why| format!("{what}: it should open, without the token: {why}"))?;

    // a redirect: the locked host sends the reader of a store on to the other host. A page
    // cannot see where a redirect leads, so a read with a token follows none, and says so
    let what = "a store its host redirects to another host";
    forget(&other);
    let moved = format!(
        "{base}locked/to/{}/open/geometry-cube-quad.zarr",
        other.port
    );
    open(&format!("{base}?store={moved}#token={LOCKED_TOKEN}"))?;
    let said = "A read with a token follows none";
    let s = wait_for("the redirect is said", Duration::from_secs(60), |s| {
        s["unopened"].as_str().is_some_and(|why| why.contains(said))
    })
    .map_err(|why| format!("{what}: Studio should say that it follows no redirect: {why}"))?;
    let _ = s;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-token-redirect.png").to_string_lossy(),
    ]);
    std::thread::sleep(Duration::from_secs(2));
    let asked: Vec<String> = other.asked.try_iter().collect();
    if let Some(request) = asked
        .iter()
        .find(|r| r.to_ascii_lowercase().contains("authorization") || r.contains(LOCKED_TOKEN))
    {
        return Err(format!(
            "{what}: the other host was sent the token:\n{request}"
        ));
    }
    Ok(())
}
