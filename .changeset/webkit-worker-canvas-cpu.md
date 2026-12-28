---
'@meerrec/core': patch
---

Воркерный `OffscreenCanvas` создаёт 2D-контекст с `willReadFrequently: true` вместо
`desynchronized: true`: кадры холста воркера читаются через `exportPng`, а
GPU-контекст на Linux WebKit (WPE, Skia Ganesh/llvmpipe) вызывал падения процесса
при открытии документов. Холст на CPU-поверхности сохраняет отрисовку и снимает
эти нативные падения.
