# Production Guide: YouTube Streaming & Google Meet Capture (Lowest RAM & CPU)

This guide covers how to run **zero-browser YouTube streaming (Tier 2)** and **continuous 720p/1080p Google Meet capture for OBS Studio or C++/Rust YouTube Live streamers (Tier 3)** using MoliPanda `v0.5.0`.

---

## 1. Tier 2: Zero-Browser YouTube / HLS / MP4 Streaming (~40–80 MB RAM)

Whenever you want to inspect, record, play, or restream a YouTube video or HLS/MP4 stream **without launching any browser**:

### Prerequisites
```bash
# Ubuntu / Debian
sudo apt install -y ffmpeg yt-dlp mpv
```

### CLI Examples
```bash
# Inspect stream metadata & direct URLs (zero browser)
molipanda stream inspect "https://www.youtube.com/watch?v=dQw4w9WgXcQ" --quality 1080p

# Record to MP4 using stream-copy (-c copy: <2% CPU, ~40-80 MB RAM)
molipanda stream record "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -o video.mp4 -q 1080p

# Relay directly to YouTube Live RTMPS without browser re-encoding
molipanda stream relay "https://example.com/live/stream.m3u8" \
  -o "rtmps://a.rtmps.youtube.com/live2/YOUR_STREAM_KEY" -q 1080p

# Play locally via mpv
molipanda stream play "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -q 1080p
```

### Via MCP (OpenCode / Rakazo / Claude)
- `stream_inspect({ "url": "...", "quality": "1080p" })`
- `stream_start({ "mode": "record", "url": "...", "destination": "out.mp4", "quality": "1080p" })`
- `stream_status({})` / `stream_stop({ "id": "stream_..." })`

---

## 2. Tier 3: Continuous Google Meet → OBS / C++ / Rust YouTube Live Streamer

Google Meet requires a real Chromium `libwebrtc` video/audio stack and a display + audio sink. MoliPanda drives **hardened `ungoogled-chromium` / Chromium** natively in pure Rust over CDP while isolating its display and audio for your external recorder/encoder.

### Prerequisites (Linux Server / Headless Box)
```bash
# Install Chromium (or ungoogled-chromium for lowest RAM/CPU) + Xvfb + PulseAudio/PipeWire utils
sudo apt install -y chromium xvfb pulseaudio-utils ffmpeg
```

### Step 1 — Launch MoliPanda MCP or CDP Server in Tier 3 Xvfb + Audio-Sink Mode
```bash
# 720p (lowest CPU on CPU-only servers)
molipanda --engine media --xvfb --audio-sink --window-size 1280x720 --kiosk \
  --profile-dir ~/.local/share/molipanda/meet_profile \
  mcp --port 8931 --no-llm

# 1080p (recommended when you have 4-8+ vCPUs or a GPU with VA-API/NVENC)
MOLIPANDA_MEDIA_GPU=1 molipanda --engine media --xvfb --audio-sink --window-size 1920x1080 --kiosk \
  --profile-dir ~/.local/share/molipanda/meet_profile \
  mcp --port 8931 --no-llm
```

### Step 2 — Check Display & Audio Monitor Name
Call `engine_status` via MCP. MoliPanda returns the exact X11 display and PulseAudio/PipeWire monitor created for this browser instance:
```json
{
  "active_tier": "media",
  "tier3_media": {
    "active_instance": {
      "display": ":95",
      "width": 1280,
      "height": 720,
      "audio_sink_name": "molipanda_sink_41234",
      "audio_monitor": "molipanda_sink_41234.monitor"
    }
  }
}
```

### Step 3 — Join Google Meet & Run `meet_optimize`
1. Navigate to the Meet link via MCP `goto` (in `--engine auto` mode, `meet.google.com` automatically escalates from Moli to Tier 3!).
2. Join as guest or with your saved `--profile-dir` Google session.
3. Call MCP `meet_optimize` to ensure mic & camera are turned OFF (eliminates local WebRTC encoding CPU), dismiss popups, and verify live decoded `<video>` dimensions (`videoWidth > 0`, `videoHeight > 0`).

### Step 4 — Attach Your C++ / Rust Streamer or FFmpeg to Xvfb + Audio Monitor
Point your capture tool at the exact `display` and `audio_monitor` from `engine_status`:

```bash
# Example FFmpeg pipeline pushing Xvfb + null-sink audio to YouTube Live RTMPS
ffmpeg -thread_queue_size 1024 -f x11grab -video_size 1280x720 -framerate 30 -i :95 \
  -thread_queue_size 1024 -f pulse -i molipanda_sink_41234.monitor \
  -c:v libx264 -preset veryfast -b:v 3000k -maxrate 3000k -bufsize 6000k -pix_fmt yuv420p -g 60 \
  -c:a aac -b:a 128k -ar 44100 \
  -f flv "rtmps://a.rtmps.youtube.com/live2/YOUR_STREAM_KEY"
```

### Step 5 — Reclaim RAM When the Call Ends
If running in `--engine auto` mode, call MCP `switch_engine`:
```json
{ "engine": "moli", "shutdown_previous": true }
```
MoliPanda kills Chromium, stops Xvfb, unloads the PulseAudio/PipeWire null sink, migrates cookies back, and drops idle RAM from ~450 MB back down to ~80 MB.

---

## 3. Desktop OBS Studio Capture (Windows / macOS / Linux Desktop)
Use `--native-window` instead of `--xvfb`:
```bash
molipanda --engine media --native-window --window-size 1920x1080 mcp --no-llm
```
Then add a **Window Capture** source in OBS Studio targeting the MoliPanda Chromium window and capture its audio via WASAPI/PulseAudio/PipeWire.

---

## 4. RAM & CPU Guardrails for Multi-Hour Streams
- **Cap V8 heap:** `MOLIPANDA_MAX_OLD_SPACE_MB=256` (already enabled by default in Tier 3).
- **Use `ungoogled-chromium`:** Lowest settled memory and lowest idle/hold CPU among full Chromium builds.
- **Spotlight layout only:** Decoding 1 host stream uses ~60–75% less CPU than decoding a 9-tile grid.
- **Linux cgroup soft cap:** Wrap long sessions with `systemd-run --user --scope -p MemoryHigh=700M molipanda ...` to keep renderer memory bounded over 6–12 hour streams.
