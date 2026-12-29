# What VanishCam is built from

VanishCam itself is under the MIT licence: see `LICENSE` (`LICENSE.txt` in a
release). A release also carries other people's work. This file says what, and
under which terms.

## MediaPipe

`mediapipe\libmediapipe.dll` is Google's MediaPipe, version 0.10.33, exactly as
published on PyPI. It finds the outline of a person, and the points of hands
and a face, in a picture. It is under the Apache License 2.0, with notices for
the code it includes: see `licenses\MediaPipe-LICENSE.txt`.

VanishCam stays on this version on purpose. Later versions of the library send
usage reports to Google and cannot be told not to; this one makes no network
connection at all. The build refuses any copy of the library that could.

## The models

| File | What it does | From |
|---|---|---|
| `models\selfie_segmenter.tflite` | Finds the outline of a person | MediaPipe Image Segmenter |
| `models\hand_landmarker.task` | Finds 21 points on each hand | MediaPipe Hand Landmarker |
| `models\face_landmarker.task` | Finds the points of a face | MediaPipe Face Landmarker |

They are Google's, published with MediaPipe under the Apache License 2.0, and
are shipped unchanged.

## Rust libraries

`vanishcam.exe` and `vanishcam_camera.dll` are built from Rust libraries listed
in `Cargo.lock` in the source. Each is under a permissive licence: MIT,
Apache 2.0, BSD, ISC, Zlib, 0BSD, the Unlicense or Unicode 3.0. The largest is
Microsoft's `windows` library (MIT or Apache 2.0).

## The camera part

The camera part follows the structure of Simon Mourier's VCamSample (MIT),
rewritten in Rust.

The source for all of VanishCam is at https://github.com/sanjeevnode/vanishcam.
