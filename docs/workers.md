# Web Worker + OffscreenCanvas

## COOP/COEP

Для `SharedArrayBuffer` нужны заголовки:

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

На хостингах, которые не отдают свои заголовки (GitHub Pages), их ставит единственный service worker сайта — наш [`scripts/pages/sw.js`](../scripts/pages/sw.js), корневой (вендоренного `coi-serviceworker.js` в демо больше нет). Корневая область нужна, чтобы воркер видел навигации демо в `/viewer/`: регистрация из корня сайта, а не из каталога демо, оставляет воркеру всю область публикации. COEP он ставит всем ответам (его спрашивает и воркер-скрипт в своём собственном ответе), кэшей не держит, а включается на первом заходе, поэтому страница перезагружается. Изоляцию получают только браузеры, умеющие встраивать кадр в изолированную страницу — сегодня это Chromium; проверка стоит и на страницах, и в самом воркере. Firefox и Safari остаются без изоляции: вьюер едет на транспорте `bytes` (ADR-0021).

Локально `vite dev` и `vite preview` сами ставят COOP/COEP/CORP прямо в [`examples/viewer/vite.config.ts`](../examples/viewer/vite.config.ts), поэтому на `http://localhost:5178/` и `http://127.0.0.1:5178/` `SharedArrayBuffer` и транспорт `sab` работают сразу, без service worker (на уже изолированной странице воркер не регистрируется). Vite в dev и preview также отдаёт `/sw.js` — тот же самый [`scripts/pages/sw.js`](../scripts/pages/sw.js) через middleware-плагин в `vite.config.ts` — на случай резерва, когда на доверенном origin (например, за локальным прокси или туннелем) собственные заголовки Vite срезаны: тогда в браузере, проходящем проверку `supportsCredentiallessFrames` (сегодня это Chromium), `isolation.ts` регистрирует воркер и один раз перезагружает страницу.

На небезопасном LAN-адресе вроде `http://192.168.x.x:5178` браузер игнорирует COOP и вообще не выставляет `navigator.serviceWorker` — ни заголовки, ни service worker не могут там дать `SharedArrayBuffer`. Открывайте демо через `localhost` / `127.0.0.1`, через SSH-проброс порта с другой машины (`ssh -L 5178:localhost:5178 user@host`) или через HTTPS.

## Слои кадра

Путь кадра выбирается один раз и исполняется тремя слоями ([ADR-0044](adr/0044-unified-execution-path.md)):

- **ExecutionPlan** — [`execution/plan.ts`](../packages/core/src/execution/plan.ts): `resolveRenderTarget` выбирает место рендера, `resolveExecutionPlan` — транспорт. Допустимые планы — `worker+sab`, `worker+bytes`, `main+bytes`; `main+sab` не создаётся: в main-режиме кадры всегда едут буферами.
- **TransportAdapter** — [`transport_sab.ts`](../packages/core/src/execution/transport_sab.ts) и [`transport_array_buffer.ts`](../packages/core/src/execution/transport_array_buffer.ts): возит кадр (SAB-кольцо или два `ArrayBuffer`), переиспользуя `FramePool`, `FrameRelay` и кадровые циклы.
- **RenderAdapter** — [`worker/execution/`](../packages/core/src/worker/execution/) (`OffscreenRenderAdapter`, `ForwardingRenderAdapter`) и [`render/render_adapter.ts`](../packages/core/src/render/render_adapter.ts) (`MainRenderAdapter`): рисует в воркере или на main.

`auto` выбирает воркер при `transferControlToOffscreen`, иначе main; явные несовместимости (`worker` без OffscreenCanvas, `sab` без COOP/COEP, `main` + `sab`) — ошибка инициализации, а не подмена.

## Протокол

См. `packages/core/src/protocol.ts`.
