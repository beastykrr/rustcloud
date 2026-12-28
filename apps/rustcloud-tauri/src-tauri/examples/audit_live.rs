//! Manual, read-only smoke. Uses no account or persistent cache. Never plays or
//! saves audio. Only the first HLS segment of an official NASA field recording
//! listed at https://www.nasa.gov/historical-sounds/ is eligible.
use rc_core::StreamKind;
use rc_net::SoundCloudClient;

#[path = "../src/color.rs"]
mod color;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = SoundCloudClient::new(None);
    let mut selected = None;
    // Match exact permalinks, not user names, approximate titles, or search rank.
    for (query, url) in [
        ("STS-131 Sound of Launch", "https://soundcloud.com/nasa/sts-131-sound-of-launch"),
        ("Apollo 11 Thats One Small Step", "https://soundcloud.com/nasa/apollo-11-thats-one-small-step-for-a-man"),
        ("Apollo 13 Houston We've Had", "https://soundcloud.com/nasa/apollo-13-houston-weve-had-a"),
    ] {
        let page = client.search_tracks(query, 30, None)?;
        println!("search: {} hits", page.items.len());
        if let Some(track) = page.items.into_iter().find(|t| t.permalink_url == url && t.artwork_url.is_some() && t.waveform_url.is_some()) {
            selected = Some(track);
            break;
        }
    }
    let track = selected.ok_or("official NASA sound not returned in search")?;
    println!("source: {}", track.permalink_url);
    let bars = client.track_waveform(track.waveform_url.as_deref().ok_or("no waveform")?, 120)?;
    if bars.len() != 120 { return Err("invalid waveform length".into()); }
    println!("waveform: {} bars", bars.len());
    let artwork = track.artwork_url.as_ref()
        .ok_or("no track artwork")?;
    let rgb = color::fetch_artwork_color(&client, artwork)?;
    println!("artwork RGB: #{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
    let plan = client.resolve_stream(track.id)?;
    let StreamKind::Hls { segments, .. } = plan.kind else { return Err("not HLS".into()); };
    let segment = segments.first().ok_or("empty HLS plan")?;
    let cdn = url::Url::parse(&segment.url)?;
    let len = client.get_bytes(&segment.url)?.len();
    if len == 0 { return Err("empty first segment".into()); }
    println!("HLS: {} bytes, CDN {}", len, cdn.host_str().ok_or("missing host")?);
    Ok(())
}
