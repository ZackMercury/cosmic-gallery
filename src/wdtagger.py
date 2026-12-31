"""Local WaifuDiffusion (WD ViT Tagger v3) worker.

The gallery keeps this process alive for a whole labeling run. For each image
it sends one line `W H\n` followed by W*H*3 RGB bytes on stdin, and reads one
JSON line back: {"tags": [["tag", score], ...], "rating": "name"}.

Run by the app with:
    PYTHONPATH=<apps/wdtagger/py> python3 wdtagger.py model.onnx selected_tags.csv
"""

import csv
import json
import os
import sys

import numpy as np
import onnxruntime as ort


def read_exact(stream, n):
    chunks = []
    got = 0
    while got < n:
        chunk = stream.read(n - got)
        if not chunk:
            return None
        chunks.append(chunk)
        got += len(chunk)
    return b"".join(chunks)


def load_tags(path):
    names = []
    categories = []
    with open(path, newline="", encoding="utf-8") as handle:
        reader = csv.DictReader(handle)
        for row in reader:
            names.append(row["name"].replace("_", " "))
            categories.append(int(row["category"]))
    general = [i for i, c in enumerate(categories) if c == 0]
    ratings = [i for i, c in enumerate(categories) if c == 9]
    return names, general, ratings


def main():
    if len(sys.argv) < 3:
        print("usage: wdtagger.py MODEL TAGS_CSV", file=sys.stderr)
        return 2
    model_path, tags_path = sys.argv[1], sys.argv[2]
    names, general, ratings = load_tags(tags_path)

    options = ort.SessionOptions()
    threads = max(1, min(4, os.cpu_count() or 1))
    options.intra_op_num_threads = threads
    options.inter_op_num_threads = 1
    options.log_severity_level = 3
    session = ort.InferenceSession(
        model_path, sess_options=options, providers=["CPUExecutionProvider"]
    )
    model_input = session.get_inputs()[0]
    input_name = model_input.name
    output_name = session.get_outputs()[0].name

    stdin = sys.stdin.buffer
    stdout = sys.stdout.buffer
    while True:
        header = stdin.readline()
        if not header:
            break
        line = header.strip()
        if not line:
            continue
        try:
            parts = line.split()
            width, height = int(parts[0]), int(parts[1])
            raw = read_exact(stdin, width * height * 3)
            if raw is None:
                break
            rgb = np.frombuffer(raw, dtype=np.uint8).reshape(height, width, 3)
            # The model expects BGR float32 in the 0..255 range.
            data = rgb[:, :, ::-1].astype(np.float32)
            shape = model_input.shape
            if len(shape) == 4 and shape[1] == 3 and shape[3] != 3:
                data = np.transpose(data, (2, 0, 1))
            batch = np.expand_dims(data, axis=0)
            preds = session.run([output_name], {input_name: batch})[0][0]
            preds = np.asarray(preds, dtype=np.float32)

            tags = []
            if general:
                idx = np.array(general)
                scores = preds[idx]
                order = np.argsort(-scores)
                for k in order:
                    score = float(scores[k])
                    if score < 0.35:
                        break
                    tags.append([names[general[int(k)]], round(score, 4)])
                    if len(tags) >= 50:
                        break
            rating = None
            if ratings:
                best = max(ratings, key=lambda i: float(preds[i]))
                rating = names[best]
            result = {"tags": tags, "rating": rating}
        except Exception as exc:  # keep the worker alive and report the file
            result = {"error": str(exc), "tags": [], "rating": None}
        stdout.write((json.dumps(result, ensure_ascii=False) + "\n").encode("utf-8"))
        stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
