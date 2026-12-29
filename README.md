# VanishCam

Disappear from your camera with a gesture.

VanishCam is a small Windows 11 program that sits between your webcam and your meeting app. Touch two fingers to your forehead and you dissolve into particles and are gone; the room stays. Do it again and you come back. Apps see it as a normal camera called "VanishCam". It runs in the background, is controlled from the terminal, and nothing leaves your PC.

**Status: early.** Everything below is built, and tested end to end on Linux and on a Windows build machine, where a photo of a person stands in for the webcam and vanishes from the real camera. It has not yet been tried with a real webcam and a real person: the gestures are tested against a simulated hand and one real photo, and have yet to be tuned on real people in real rooms.

## Getting started

You need Windows 11 and a webcam, with camera access switched on in Settings, Privacy & security, Camera.

1. **Download** the newest zip from [Releases](https://github.com/sanjeevnode/vanishcam/releases/latest) and unzip it. Keep all the files and folders together. Each release lists the SHA-256 of its zip.
2. **Start it.** Open a terminal in the unzipped folder and run `.\vanishcam start`. The first start adds the camera to Windows, and Windows asks for administrator permission once. The program is not signed yet, so Windows may also warn about an unknown publisher: choose **More info**, then **Run anyway**. Ticking **Unblock** in the zip's Properties before unzipping avoids that warning.
3. **Choose the camera** called "VanishCam (Windows Virtual Camera)" in your app: Meet, Zoom, Teams, the Windows Camera app. You should see yourself, as with your webcam.
4. **Vanish.** Touch two fingers to your forehead and hold for a moment. You dissolve, and the room stays. The same gesture brings you back. From the terminal, `.\vanishcam disappear` and `.\vanishcam reappear` do the same.
5. **Stop** when you are done: `.\vanishcam stop`. The camera goes from camera lists.

Good to know:

- **Nothing has to be photographed first.** VanishCam learns your room by itself while the picture runs, which takes a second or two.
- **If the place where you were looks blurry,** lean well aside or step out of the picture for two seconds, once. What is right behind you is the one part of the room it has never seen, so it guesses there until it has.
- **To learn a gesture,** run `.\vanishcam overlay on` and watch the camera's picture: it shows your hand as VanishCam sees it and says in words what it is waiting for. Everyone who sees your camera sees this too, so `.\vanishcam overlay off` before a real call.
- **If something is not right,** `.\vanishcam doctor` says what is missing, and `.\vanishcam status` says what it is doing.

The zip has the same steps in more detail in `README.txt`, and the pictures below in its `gestures` folder.

## The gestures

Five to choose from. One is in use at a time, and the same one hides you and brings you back. Either hand works. A gesture counts once: take your hand away before making it again.

<img src="docs/gestures/forehead.svg" width="300" align="left" alt="Two fingers touching the forehead">

**Forehead touch** · `forehead` · the one in use unless you change it

Raise your index and middle fingers and curl the other two. Touch the fingertips to your forehead and hold for a moment.

<br clear="left">

<img src="docs/gestures/wipe.svg" width="300" align="left" alt="An open hand sweeping across in front of the face">

**Face wipe** · `wipe`

Hold an open hand beside your face, level with it. Sweep it across in front of your face to the other side, in under a second. Either direction.

<br clear="left">

<img src="docs/gestures/poof.svg" width="300" align="left" alt="A fist beside the head, then the same hand open">

**Poof** · `poof`

Hold a closed fist up beside your head for a moment. Then spring all your fingers open at once, without moving the hand away.

<br clear="left">

<img src="docs/gestures/circle.svg" width="300" align="left" alt="A pointing finger drawing a circle in the air">

**Air circle** · `circle`

Point with your index finger, the other fingers curled. Draw one full circle in the air, about the size of your face, in about a second. Either direction.

<br clear="left">

<img src="docs/gestures/snap.svg" width="300" align="left" alt="Thumb and middle finger pressed together, then snapped">

**Snap** · `snap`

Raise your hand and press your thumb and middle finger together for a moment. Then snap. It is seen, not heard: the microphone is never used.

<br clear="left">

```
.\vanishcam gestures              lists them and shows which is in use
.\vanishcam gesture use wipe      forehead, wipe, poof, circle or snap
.\vanishcam gesture off           stop looking for gestures; the commands still work
.\vanishcam set hold 0.6          how long the forehead touch must be held, in seconds
```

The gestures have been tested with a simulated hand, not yet tuned on real ones. If one fires when it should not, or will not fire, `.\vanishcam record trouble.jsonl` writes ten seconds of the tracked points of your hands and face to a file, as numbers with no picture, which is what is needed to fix it.

## What works now

| | |
|---|---|
| `vanishcam start` | Starts the background program. The camera appears in camera lists as "VanishCam (Windows Virtual Camera)" and shows your webcam. The first time, and after an update, it adds the camera to Windows, which asks for administrator permission once |
| The room | Nothing has to be photographed. VanishCam learns your room by itself while the picture runs, from wherever you are not, and fills the place your body covers from that. What it has never seen, right behind where you have sat all along, it guesses from the colours around, until you lean or step aside once |
| `vanishcam background capture`, `status`, `clear` | Optional. A photo of the room empty makes all of it known at once and is kept for next time. `status` says how much of the room is known |
| The gesture | With an app showing the camera: two fingers to your forehead, held for a moment. You dissolve; the same gesture brings you back |
| `vanishcam disappear`, `reappear`, `toggle` | The same from the terminal, gestures or not |
| `vanishcam gestures`, `gesture use <name>`, `gesture on`, `off` | Five gestures to choose from: `forehead`, `wipe`, `poof`, `circle`, `snap`. One is in use at a time |
| `vanishcam overlay on`, `off` | Draws what VanishCam sees onto the picture: the hand, the place on the face the gesture uses, and in words what it is waiting for. For learning and tuning a gesture. Each frame waits for the hand to be found in it, so the drawing sits on your hand and does not trail behind it |
| `vanishcam record <file>` | Writes the tracked points of your hands and face to a file, as numbers with no picture, to work out why a gesture misbehaves |
| `vanishcam status` | What it is doing: the webcam, whether an app is using the camera, whether you are showing, how much of the room is known, the speed, and how much delay VanishCam adds to the picture |
| `vanishcam webcams`, `webcam <number or name>` | Lists the webcams and chooses one |
| `vanishcam get`, `set <name> <value>` | Settings: how long a pose is held, how long the dissolve takes, how many specks, which way they drift, how far the mask reaches past your outline |
| `vanishcam dashboard on`, `off`, `open` | An overview page in your browser: the live preview, the status, and the gesture picker. Off by default. Only this PC can open it, with the link the command gives; it can change nothing but the gesture |
| `vanishcam tray on`, `off` | An icon by the clock with a small menu. Off by default |
| `vanishcam set shortcut ctrl+alt+v` | A keyboard shortcut that hides you and brings you back from any app. None by default |
| `vanishcam autostart on`, `off` | Start when you sign in to Windows. Off by default |
| `vanishcam selftest` | Opens the camera the way an app would, in both formats it offers, and checks the picture |
| `vanishcam doctor` | Checks that everything it needs is in place |
| `vanishcam logs` | The end of the logs |
| `vanishcam stop` | Stops it. The camera goes from camera lists |
| `vanishcam camera install`, `uninstall` | Adds, updates or removes the camera by hand. `start` adds it by itself when needed |

The camera keeps running while you are gone: the room around your outline stays live, and only the place your body covers is filled in. The webcam is only switched on while something needs it: an app using the camera, the dashboard's preview, or the photo of the room being taken. If there is no picture to show, the camera shows a card that says why. While you are hidden, it never shows anything that could show you: if the webcam drops out, it shows the empty room.

## Versions

Releases number themselves. Every push to `main` that passes all checks, including the camera run on Windows, is released as the next patch version: `v0.1.0`, `v0.1.1`, `v0.1.2` and so on. The number is worked out from the release tags and built into the program, so `vanishcam --version` matches the release it came from. The source files are not changed for a release.

To start a new line, such as `0.2.0` or `1.0.0`, raise `version` under `[workspace.package]` in `Cargo.toml`. The next release is then exactly that version, and patch numbers carry on from there.

Builds of branches and pull requests are not released. They are marked as development builds of their commit, such as `0.1.3-dev.1a2b3c4`, and can be downloaded from the run under [Actions](https://github.com/sanjeevnode/vanishcam/actions).

## How it is put together

```
crates/
  camera-link/     what the two sides agree on: names, sizes, the shared-memory layout
  camera-source/   the camera part: vanishcam_camera.dll, loaded by Windows' camera service
  engine/          frames in, frames out: the outline, the saved background, the dissolve,
                   and the gestures: rules on the tracked points of a hand and a face
  mediapipe/       Rust bindings to MediaPipe's C library: outline, hands, face
  app/             vanishcam.exe: the commands and the background program
xtask/             chores: fetch MediaPipe and the models, assemble a release folder
```

Windows 11 lets a program add a camera, but the frames must come from a component that Windows loads into its own camera service. That is `vanishcam_camera.dll`. The background program writes each finished frame into a block of shared memory, and the camera part hands it to whichever app has the camera open. When no fresh frame is there, the camera shows a plain card. It never shows the raw webcam by accident.

## Building

You need [Rust](https://rustup.rs). On Linux, also `libegl1` and `libgles2` for the MediaPipe tests.

```
cargo xtask fetch        # MediaPipe 0.10.33, the models and the test photo, each checked against a known SHA-256
cargo test --workspace
cargo xtask dist         # Windows only: builds the release folder in dist/vanishcam
cargo xtask version      # the version the next release gets
```

The engine and the bindings build and test on Linux, where a photo stands in for the webcam. On every push, GitHub's Windows machine also installs the camera, starts it, and watches it the way an app would while a photo of a person vanishes and comes back.

The camera only exists on Windows, but its code is type-checked from Linux:

```
cargo clippy --target x86_64-pc-windows-msvc -p vanishcam -p vanishcam-camera-source -- -D warnings
```

## Nothing leaves your PC

VanishCam makes no network connections. The dashboard, when you switch it on, answers on this PC's own address only (`127.0.0.1`), which never leaves the machine; its page loads nothing from anywhere else.

It uses MediaPipe for vision, pinned to version **0.10.33** on purpose. From 0.10.35 on, MediaPipe's library reports usage to Google and has no switch to turn that off. 0.10.33 is the last release without it: its Windows library does not link a networking library at all, and a traced test run on Linux made no network calls. `cargo xtask fetch` refuses any MediaPipe library that contains the logging address or a Windows networking library.

## Thanks

- [MediaPipe](https://github.com/google-ai-edge/mediapipe) (Apache 2.0) for the vision models and library. [THIRD-PARTY.md](THIRD-PARTY.md) lists everything a release carries.
- Simon Mourier's [VCamSample](https://github.com/smourier/VCamSample) (MIT), the public sample for the Windows 11 virtual camera API, which the camera part follows in structure.

## Licence

MIT. See [LICENSE](LICENSE).
