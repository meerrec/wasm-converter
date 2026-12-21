#!/usr/bin/env python3
"""Проверяет сохранённые Office references без изменения корпуса."""

import hashlib
import io
import json
from pathlib import Path

from jsonschema import Draft202012Validator
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
REFERENCE_ROOT = ROOT / "test-fixtures/strict-viewer/references"
EXPECTED_COUNTS = {
    "captures": 1936,
    "identicalCaptures": 1936,
    "differentCaptures": 0,
    "manifestErrors": 0,
    "pdfs": 20,
}
LFS_POINTER = b"version https://git-lfs.github.com/spec/v1"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def validate_png(path, metadata, label):
    """Сверить фактические байты, формат и геометрию PNG с manifest."""
    errors = []
    if not path.is_file():
        return [f"{label}: missing capture {path}"]
    data = path.read_bytes()
    if data.startswith(LFS_POINTER):
        errors.append(f"{label}: Git LFS pointer instead of PNG: {path}")
    if len(data) != metadata["bytes"]:
        errors.append(f"{label}: capture byte count mismatch: {path}")
    if sha256(data) != metadata["sha256"]:
        errors.append(f"{label}: capture digest mismatch: {path}")
    if len(data) > 4 * 1024 * 1024:
        errors.append(f"{label}: capture exceeds 4 MiB: {path}")
    try:
        with Image.open(io.BytesIO(data)) as image:
            image.verify()
        with Image.open(io.BytesIO(data)) as image:
            if image.format != "PNG":
                errors.append(f"{label}: capture format is {image.format}, expected PNG: {path}")
            if list(image.size) != [metadata["width"], metadata["height"]]:
                errors.append(f"{label}: capture dimensions mismatch: {path}")
            expected_mode = {"RGB8": "RGB", "RGBA8": "RGBA"}[metadata["colorType"]]
            if image.mode != expected_mode:
                errors.append(f"{label}: capture color type mismatch: {path}")
    except Exception as error:
        errors.append(f"{label}: invalid PNG {path}: {error}")
    return errors


def validate_pdf(path, expected_sha256, label):
    errors = []
    if not path.is_file():
        return [f"{label}: missing reference PDF {path}"]
    data = path.read_bytes()
    if data.startswith(LFS_POINTER):
        errors.append(f"{label}: Git LFS pointer instead of PDF: {path}")
    if not data.startswith(b"%PDF-"):
        errors.append(f"{label}: invalid PDF signature: {path}")
    if sha256(data) != expected_sha256:
        errors.append(f"{label}: reference PDF digest mismatch: {path}")
    return errors


def validate_repeatability(repeatability, captures, pdfs):
    """Привязать evidence к digest текущего проверенного corpus."""
    errors = []
    if not repeatability.get("repeatable"):
        errors.append("Saved Office reference repeatability did not pass")
    for key, expected in EXPECTED_COUNTS.items():
        actual = repeatability.get("summary", {}).get(key)
        if actual != expected:
            errors.append(f"Reference repeatability {key}: expected {expected}, got {actual}")

    evidence = {}
    for result in repeatability.get("results", []):
        capture_id = result.get("id")
        if capture_id is None:
            continue
        if capture_id in evidence:
            errors.append(f"Duplicate reference repeatability evidence: {capture_id}")
        evidence[capture_id] = result
    for capture_id, expected_sha256 in captures.items():
        result = evidence.get(capture_id)
        if result is None:
            errors.append(f"Missing reference repeatability evidence: {capture_id}")
        elif result.get("firstSha256") != expected_sha256:
            errors.append(f"Reference repeatability is not bound to current capture: {capture_id}")
    for capture_id in evidence.keys() - captures.keys():
        errors.append(f"Unexpected reference repeatability evidence: {capture_id}")

    pdf_evidence = {item.get("manifest"): item for item in repeatability.get("pdfs", [])}
    for relative, expected_sha256 in pdfs.items():
        result = pdf_evidence.get(relative)
        if result is None:
            errors.append(f"Missing reference PDF repeatability evidence: {relative}")
        elif result.get("firstSha256") != expected_sha256:
            errors.append(f"Reference PDF repeatability is not bound to current file: {relative}")
    return errors


def validate(root=ROOT):
    reference_root = root / "test-fixtures/strict-viewer/references"
    schema = json.loads((root / "docs/strict-viewer/manifest.schema.json").read_text(encoding="utf-8"))
    validator = Draft202012Validator(schema)
    manifests = sorted(reference_root.rglob("manifest.json"))
    errors = []
    capture_digests = {}
    pdf_digests = {}

    for manifest_path in manifests:
        relative = manifest_path.relative_to(root)
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        for error in validator.iter_errors(manifest):
            errors.append(f"{relative}: {'/'.join(map(str, error.path))}: {error.message}")
        source = root / manifest["source"]["path"]
        if not source.is_file():
            errors.append(f"{relative}: missing source {source}")
        else:
            data = source.read_bytes()
            if sha256(data) != manifest["source"]["sha256"]:
                errors.append(f"{relative}: source digest mismatch")
            if len(data) != manifest["source"]["bytes"]:
                errors.append(f"{relative}: source byte count mismatch")
        for capture in manifest["captures"]:
            capture_id = capture["id"]
            if capture_id in capture_digests:
                errors.append(f"{relative}: duplicate capture ID {capture_id}")
            capture_digests[capture_id] = capture["image"]["sha256"]
            image = manifest_path.parent / capture["image"]["uri"]
            errors.extend(validate_png(image, capture["image"], relative))
        if manifest["view"]["mode"] == "pdf":
            exported = manifest["reference"]["exportedPdf"]
            pdf = manifest_path.parent / exported["uri"]
            evidence_key = str(manifest_path.relative_to(reference_root))
            pdf_digests[evidence_key] = exported["sha256"]
            errors.extend(validate_pdf(pdf, exported["sha256"], relative))

    repeatability_path = root / "docs/strict-viewer/stage-1-reference-repeatability.json"
    repeatability = json.loads(repeatability_path.read_text(encoding="utf-8"))
    errors.extend(validate_repeatability(repeatability, capture_digests, pdf_digests))

    if len(manifests) != 84:
        errors.append(f"Expected 84 manifests, found {len(manifests)}")
    if len(capture_digests) != EXPECTED_COUNTS["captures"]:
        errors.append(f"Expected 1936 captures, found {len(capture_digests)}")
    if len(pdf_digests) != EXPECTED_COUNTS["pdfs"]:
        errors.append(f"Expected 20 reference PDFs, found {len(pdf_digests)}")
    return errors, len(manifests), len(capture_digests), len(pdf_digests)


def main():
    errors, manifests, captures, pdfs = validate()
    if errors:
        for error in errors:
            print(f"ERROR: {error}")
        return 3
    print(f"PASS: {manifests} manifests, {captures} PNG captures, {pdfs} PDFs; sources, schema, bytes, dimensions, digests and saved Office repeatability valid")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
