# Recorded gestures

Recordings made with `vanishcam record <file>` go here, to be replayed by the
tests. A recording holds the tracked points of hands and a face as numbers. It
holds no picture, so it can be shared and kept in a public repository without
showing anyone.

The gesture a recording is of is written in its first line. How many times
the gesture should fire when it is replayed is in the file's name:

```
forehead-fires-1.jsonl          one clean forehead touch
forehead-scratching-fires-0.jsonl   scratching the forehead: must not count
wipe-three-times-fires-3.jsonl
```

`cargo test -p vanishcam-engine --test recorded` replays every file in this
folder and checks the count.
