"""Compares the Rust face pipeline against OpenCV's reference implementation.

Runs `cargo run --release --example face_dump` on the given images and the
same detection/embedding steps the old Python worker used, then reports
bbox differences and the cosine similarity between matching embeddings.

Usage (from server-rs/):
    python tools/parity_check.py <image>...

Requires opencv-python and numpy. Exits non-zero if a face is found by only
one implementation (unless its score is within 0.01 of the threshold) or any
embedding pair has cosine similarity below 0.99.
"""

import json
import subprocess
import sys
from pathlib import Path

import cv2
import numpy as np

MODELS = Path(__file__).resolve().parents[2] / "server" / "data" / "models"
MIN_SIMILARITY = 0.99
SCORE_THRESHOLD = 0.8
# Detections this close to the threshold can legitimately flip either way due
# to tiny decoder/inference float differences.
BORDERLINE = 0.01
MAX_MATCH_DISTANCE = 5.0


def opencv_faces(path):
    img = cv2.imread(path)
    yunet = cv2.FaceDetectorYN.create(
        str(MODELS / "face_detection_yunet_2023mar.onnx"), "", (320, 320), SCORE_THRESHOLD, 0.3, 5000
    )
    sface = cv2.FaceRecognizerSF.create(str(MODELS / "face_recognition_sface_2021dec.onnx"), "")
    h, w, _ = img.shape
    yunet.setInputSize((w, h))
    _, faces = yunet.detect(img)
    if faces is None:
        return []
    return [
        {
            "bbox": face[:4],
            "score": float(face[14]),
            "embedding": sface.feature(sface.alignCrop(img, face))[0],
        }
        for face in faces
    ]


def bbox_distance(a, b):
    return float(np.abs(np.subtract(a["bbox"], b["bbox"])).sum())


def check_unmatched(label, faces, others):
    """Faces with no counterpart are only acceptable near the threshold."""
    ok = True
    for face in faces:
        if others and min(bbox_distance(face, o) for o in others) <= MAX_MATCH_DISTANCE:
            continue
        borderline = face["score"] - SCORE_THRESHOLD < BORDERLINE
        print(f"  unmatched {label} face, score {face['score']:.4f}"
              f" ({'borderline, ignored' if borderline else 'FAIL'})")
        ok &= borderline
    return ok


def cosine(a, b):
    a, b = np.asarray(a, np.float64), np.asarray(b, np.float64)
    return float(a @ b / (np.linalg.norm(a) * np.linalg.norm(b)))


def main(images):
    proc = subprocess.run(
        ["cargo", "run", "--quiet", "--release", "--example", "face_dump", "--", *images],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        print(proc.stderr, file=sys.stderr)
        return 1
    rust_results = {r["path"]: r["faces"] for r in json.loads(proc.stdout)}

    ok = True
    for path in images:
        ref = opencv_faces(path)
        got = rust_results[path]
        print(f"{path}: opencv={len(ref)} faces, rust={len(got)} faces")
        ok &= check_unmatched("opencv", ref, got)
        ok &= check_unmatched("rust", got, ref)
        for i, r in enumerate(ref):
            if not got:
                break
            g = min(got, key=lambda g: bbox_distance(g, r))
            if bbox_distance(g, r) > MAX_MATCH_DISTANCE:
                continue
            bbox_diff = np.abs(np.subtract(g["bbox"], r["bbox"])).max()
            sim = cosine(g["embedding"], r["embedding"])
            print(f"  face {i}: max bbox diff {bbox_diff:.2f}px, embedding cosine {sim:.5f}")
            if sim < MIN_SIMILARITY:
                ok = False

    print("PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
