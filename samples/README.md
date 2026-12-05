# Sample video

`demo.mp4` is a small synthetic clip for manually testing Cropper. It was not
downloaded from a video site and contains no third-party footage.

| Property | Value |
| --- | --- |
| Duration | 12 seconds |
| Resolution | 1280 × 720 |
| Frame rate | 30 fps |
| Video | H.264 |
| Audio | AAC, silent stereo |
| Size | ≈ 1.1 MB |

It is the clip shown in the screenshots in the repository README. The moving
gradient makes it easy to see whether seeking and trimming produce the expected
frames, while the silent audio track is enough to exercise the audio mapping and
MP3 preset.

Open it with:

```bash
./target/release/cropper samples/demo.mp4
```

## Regenerating

The clip is generated with FFmpeg and the `gradients`, `vignette`, and
`drawtext` filters. From the project root:

```bash
make sample
```

If DejaVu Sans is not installed, point the target at another bold font:

```bash
make sample SAMPLE_FONT=/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf
```

The gradient animation is randomized by FFmpeg, so a regenerated file will
look similar but will not be byte-identical to the committed one.
