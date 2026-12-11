# homelab-server (Rust)

Rust rewrite of the Python media/faces server in [`../server`](../server). It serves the same HTTP API to the Flutter app and can use the same data directory (`faces.db`, thumbnails, embeddings, models).

## Quick start

1. Download the build for your system from the repository's **Actions** tab (latest "Build" run, under Artifacts) or from **Releases**: `homelab-server-windows-x64.zip`, `homelab-server-linux-x64.tar.gz` or `homelab-server-linux-arm64.tar.gz`. The Android app is `homelab-photos.apk`.
2. Extract it and run `homelab-server.exe` (Windows) or `./homelab-server` (Linux). On Windows, allow it through the firewall on **private networks** when asked, or phones won't reach it.
3. The admin page opens in your browser (`http://127.0.0.1:8001`). It shows:
   - **Connect your phone**: the Wi-Fi address (e.g. `http://192.168.1.10:8000`) as a QR code and as text. The public tunnel address gets a QR code too.
   - **Shared folders**: the folders whose photos, videos and documents the app shows, merged into one gallery (defaults to your Pictures folder). Paste a path and click **Add folder**; **Remove** takes one out. If two folders contain a file with the same name, the one listed first is shown.
   - **Access from anywhere**: exposes the server to the internet through a tunnel (below).
4. Install the APK on your phone and open it. In the server dialog tap **Scan QR code** and point the camera at the code on the admin page (or type the address). Tap the Online/Offline indicator to change the server later. The app opens on three folders, Photos, Videos and Documents; tapping a document downloads it and opens it in a PDF or Office app on the phone.

Everything the server creates (database, thumbnails, models, settings) goes to a `data` folder next to the executable. Install `ffmpeg` for video thumbnails (`winget install ffmpeg`, `sudo apt install ffmpeg`). On Linux the binary needs OpenSSL 3 (Ubuntu 22.04+, Debian 12+).

### Access from anywhere

The admin page can start one of three tunnels. `cloudflared` or `ngrok` is used from `PATH` or downloaded into `data/bin` on first use, and the tunnel stops when the server does.

| Option | Needs | Address |
| --- | --- | --- |
| Cloudflare quick tunnel | nothing | random `https://….trycloudflare.com`, new on every start |
| Cloudflare tunnel | a tunnel token from the Cloudflare Zero Trust dashboard | your own hostname |
| ngrok | an authtoken from the ngrok dashboard | random, or your free static domain |

Tokens are stored in `data/settings.json`; keep that file private. With "Start automatically" ticked, the tunnel comes back when the server restarts.

**The API has no login.** Anyone who has the public address can see your photos, so only share it with people you trust and stop the tunnel when you don't need it.

The admin page only listens on `127.0.0.1` and rejects requests from other sites, so it can't be reached from your network or the internet.

## Binaries

- `homelab-server`: the HTTP API (axum), the admin page, and the face pipeline running in the background.
- `worker`: the face pipeline on its own (scan photos, detect faces, store embeddings, cluster into persons), like `worker.py`. Only needed with `FACE_WORKER=false`.

## Building from source

- Rust (stable) and a C compiler (on Windows, the MSVC build tools that Rust needs anyway). libjpeg-turbo, used for fast thumbnails, is compiled from source; no CMake or NASM is needed.
- `ffmpeg` on `PATH`, for video thumbnails.
- Internet access on first use. The face models (if missing) and ONNX Runtime 1.32.0 are downloaded into the data directory. To use an existing ONNX Runtime (1.17 or newer), set `ORT_DYLIB_PATH` instead.

```powershell
cd server-rs
copy .env.example .env   # optional
cargo run --release                     # HTTP server on 0.0.0.0:8000, admin page on 127.0.0.1:8001
cargo run --release --bin worker        # hourly face processing loop
cargo run --release --bin worker -- --once   # single pass, then exit
```

Pushing to `main` runs [`.github/workflows/build.yml`](../.github/workflows/build.yml), which tests and builds the server for Windows x64, Linux x64 and Linux arm64 and builds the release APK. Each push to `main` publishes them to the **Latest build** pre-release on the Releases page, and pushing a `v*` tag (e.g. `git tag v1.0.0; git push origin v1.0.0`) creates a versioned release.

## Configuration

Settings are read from environment variables or from `.env` (in the current folder or next to the executable):

| Variable | Default |
| --- | --- |
| `CAMERA_DIR` | the folders saved from the admin page, else your Pictures folder. Several folders are separated by `;` on Windows and `:` on Linux. Setting it locks the admin page's folder list. |
| `DATA_DIR` | `../server/data` when run from this repository (shared with the Python server), else `data` next to the executable |
| `HOST` / `PORT` | `0.0.0.0` / `8000` |
| `ADMIN_PORT` | `PORT + 1` |
| `OPEN_BROWSER` | `true`: open the admin page on startup |
| `FACE_WORKER` | `true`: run the face pipeline in the background (on startup, then hourly or when the shared folders change) |
| `ORT_DYLIB_PATH` | unset: uses `DATA_DIR/onnxruntime`, downloaded if missing |
| `RUST_LOG` | `info,ort=error` |

Logs go to stderr and are appended to `DATA_DIR/app.log` in the same line format as the Python logger, so `GET /logs/` shows both.

## API

These match the FastAPI server:

- `GET /`: health check.
- `GET /media/?skip=0&limit=50&filter_type=image|video|document`: files in all shared folders, newest first. Without `filter_type`, photos and videos only. Documents are PDF, Word (`doc`, `docx`, `odt`, `rtf`), PowerPoint (`ppt`, `pptx`, `pps`, `ppsx`, `odp`), Excel (`xls`, `xlsx`, `ods`, `csv`), `txt`, `md` and `epub`.
- `GET /media/{filename}/thumbnail`: 256px JPEG, cached in `DATA_DIR/thumbnails`.
- `GET /media/{filename}/full`: the original file.
- `GET /media/{filename}/stream`: video with HTTP Range support.
- `GET /logs/?limit=100`
- `GET /faces/persons`, `GET /faces/person/{id}`, `PUT /faces/person/{id}/name` (`{"name": ...}`).
- `POST /faces/search`: multipart `file`. Returns the closest person if cosine similarity is above 0.5.

Differences from the Python server:

- Filenames containing path separators, or equal to `.`/`..`, get a 400 response (the Python version allowed path traversal).
- `/full` and `/stream` also support `HEAD`, `ETag` and `If-Modified-Since`.
- Video thumbnails keep their aspect ratio instead of being stretched to 256x256, and image thumbnails respect EXIF orientation.
- On startup, missing thumbnails for everything in the shared folders are generated in the background (on a quarter of the CPU threads), so the gallery is fast on first open. Requests are served meanwhile.
- `/media/` always includes `skip` and `limit`, even when it returns an error.

## Face pipeline

The pipeline reimplements OpenCV's `FaceDetectorYN` (YuNet) and `FaceRecognizerSF` (SFace) on top of ONNX Runtime, so embeddings already stored by the Python worker remain comparable:

- Detection uses YuNet on the full-resolution image (EXIF orientation applied), padded to a multiple of 32, with score threshold 0.8 and NMS 0.3. The model declares a fixed 640x640 input, so it is patched at load time to accept any size; the graph itself is size-agnostic.
- Each face is aligned to 112x112 with a 5-point similarity transform and passed through SFace, which produces a 128-d embedding. Embeddings are stored as float32 `.npy` files under `DATA_DIR/embeddings`.
- Clustering uses DBSCAN with cosine distance, `eps=0.3` and `min_samples=2`. Its labels match scikit-learn's.

`tools/parity_check.py` compares the Rust pipeline against OpenCV on any images (it needs `opencv-python` and `numpy`):

```powershell
python tools/parity_check.py photo1.jpg photo2.jpg
```

On test photos, including a 58-person group shot, boxes match within 0.35 px and embeddings have cosine similarity of 0.99 or more against OpenCV's.

## Performance

Measured against the Python server on the same machine (Intel i5-12450H, Windows 11). HTTP numbers come from `oha` with 16 connections; both servers log every request to `app.log`.

| Workload | Python | Rust |
| --- | --- | --- |
| Worker, 30 photos at 12 MP (about 1,300 faces) | 62.3 s | 19.1 s |
| `GET /media/` over 5,000 files | 30 req/s | 1,880 req/s |
| `GET /logs/?limit=100` | 320 req/s | 9,200 req/s |
| `GET /faces/persons` | 290 req/s | 5,370 req/s |
| Cached thumbnail | 1,040 req/s | 5,350 req/s |
| `/full` for a 3 MB JPEG | 155 req/s | 1,910 req/s |
| `/stream` with a 1 MB range | 720 req/s | 3,840 req/s |
| Health check | 2,200 req/s | 8,240 req/s |
| First thumbnail of a 12 MP photo | 50 ms | 33 ms |

What makes the difference:

- The worker decodes the next photo while the current one is in the models, embeds all faces of a photo in one batched SFace call, and clusters with a parallel DBSCAN (0.3 s instead of 26 s).
- ONNX Runtime runs with half the logical cores. Its default (one thread per physical core) includes the efficiency cores of hybrid CPUs, which slowed detection by up to 1.7x.
- Image thumbnails are decoded by libjpeg-turbo at 1/8 scale, and new thumbnails are sent from memory instead of being re-read from disk.
- `/logs` reads only the end of `app.log` and keeps its file handle open; on Windows, reopening a log that keeps growing triggers an antivirus scan of the whole file each time.

The exception is the first thumbnail of a video, about 110 ms against 60 ms, because starting `ffmpeg` takes about 70 ms. Startup pre-generation keeps this out of the way.

## Tests

```powershell
cargo test
cargo clippy --all-targets
```
