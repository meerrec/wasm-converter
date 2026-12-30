import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { CloudUpload, TriangleAlert, X } from 'lucide-react'
import type { DocxViewerHandle, PageInfo, TextRun } from '@meerrec/core'
import { loadFontsForDocument } from '@meerrec/core'
import EngineCanvas from '@/components/EngineCanvas'
import Sidebar from '@/components/Sidebar'
import Toolbar from '@/components/Toolbar'
import type { SearchApi } from '@/components/Toolbar'
import { Button } from '@/components/ui/button'
import { buildHeadings, pageTops } from '@/lib/document'
import type { TocItem } from '@/lib/document'
import { resolveBundledFont } from '@/engine/fonts'

const MIN_ZOOM = 0.5
const MAX_ZOOM = 2

export default function Home() {
  const [viewer, setViewer] = useState<DocxViewerHandle | null>(null)
  const [scroller, setScroller] = useState<HTMLElement | null>(null)
  const [overlay, setOverlay] = useState<HTMLElement | null>(null)

  const [docTitle, setDocTitle] = useState<string | null>(null)
  const [pages, setPages] = useState<PageInfo[]>([])
  const [runs, setRuns] = useState<TextRun[]>([])
  const [headings, setHeadings] = useState<TocItem[]>([])
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const [zoom, setZoom] = useState(1)
  const [fit, setFit] = useState(1)
  const [query, setQuery] = useState('')
  const [current, setCurrent] = useState(0)
  const [pageIdx, setPageIdx] = useState(0)
  const [sidebarOpen, setSidebarOpen] = useState(false)
  const [missingFonts, setMissingFonts] = useState<string[]>([])
  const fontAbort = useRef<AbortController | null>(null)
  // Тик ресайза: пересчёт fit и геометрии оверлея.
  const [sizeTick, setSizeTick] = useState(0)
  const demoLoaded = useRef(false)

  const zoomEff = zoom * fit
  const tops = useMemo(() => pageTops(pages), [pages])
  const stackWidth = useMemo(() => pages.reduce((w, p) => Math.max(w, p.width), 0), [pages])

  /** Открыть документ в движке и подтянуть текстовый слой для поиска/оглавления. */
  const openBuffer = useCallback(
    async (buffer: ArrayBuffer, title: string) => {
      if (!viewer) return
      setBusy(true)
      setError(null)
      try {
        const opened = await viewer.open(buffer)
        setPages(opened)
        setDocTitle(title)
        viewer.scrollTo(0, 0)
        const layer = await viewer.getFullTextLayer()
        setRuns(layer.runs)
        setHeadings(buildHeadings(layer.runs, opened))
        setQuery('')
        setCurrent(0)
        setPageIdx(0)
        setMissingFonts([...viewer.missingFonts])

        // Шрифты, которых нет в движке: скачиваем из @meerrec/fonts,
        // регистрируем и перераскладываем документ одним relayout в конце.
        // Предыдущую загрузку отменяем, чтобы чужие шрифты не ушли в новый
        // документ; после перераскладки обновляем страницы и текстовый слой.
        fontAbort.current?.abort()
        if (viewer.missingFonts.length > 0) {
          const controller = new AbortController()
          fontAbort.current = controller
          void loadFontsForDocument(viewer, resolveBundledFont, {
            faces: ['regular', 'bold', 'italic', 'bold-italic'],
            signal: controller.signal,
          })
            .then(async () => {
              if (controller.signal.aborted) return
              setPages(viewer.pages)
              const refreshed = await viewer.getFullTextLayer()
              if (controller.signal.aborted) return
              setRuns(refreshed.runs)
              setHeadings(buildHeadings(refreshed.runs, viewer.pages))
              setMissingFonts([...viewer.missingFonts])
            })
            .catch(() => undefined)
        }
      } catch {
        setError(`Не удалось прочитать «${title}» — файл повреждён или не является документом .docx.`)
      } finally {
        setBusy(false)
      }
    },
    [viewer],
  )

  // Демо-документ при старте: один раз после создания вьюера.
  useEffect(() => {
    if (!viewer || demoLoaded.current) return
    demoLoaded.current = true
    fetch(`${import.meta.env.BASE_URL}demo.docx`)
      .then((r) => {
        if (!r.ok) throw new Error('demo fetch failed')
        return r.arrayBuffer()
      })
      .then((buf) => openBuffer(buf, 'Демо-документ'))
      .catch(() => setError('Не удалось загрузить демо-документ. Откройте свой файл .docx.'))
  }, [viewer, openBuffer])

  const openFile = useCallback(
    async (file: File) => {
      if (!/\.docx$/i.test(file.name)) {
        setError(`«${file.name}» — не файл .docx. Выберите документ Word в формате .docx.`)
        return
      }
      const buffer = await file.arrayBuffer()
      await openBuffer(buffer, file.name.replace(/\.docx$/i, ''))
    },
    [openBuffer],
  )

  // Автоподгон ширины страниц на узких экранах + ресайз-наблюдатель.
  useEffect(() => {
    if (!scroller) return
    const ro = new ResizeObserver(() => setSizeTick((t) => t + 1))
    ro.observe(scroller)
    return () => ro.disconnect()
  }, [scroller])

  useEffect(() => {
    if (!scroller || stackWidth === 0) return
    const available = scroller.clientWidth - 32
    setFit(Math.min(1, available / stackWidth))
  }, [scroller, stackWidth, sizeTick])

  useEffect(() => {
    viewer?.setZoom(zoomEff)
  }, [viewer, zoomEff])

  // Номер видимой страницы — по прокрутке, как pageAt вьюера.
  useEffect(() => {
    if (!scroller || pages.length === 0) return
    let raf = 0
    const onScroll = () => {
      cancelAnimationFrame(raf)
      raf = requestAnimationFrame(() => {
        const scroll = scroller.scrollTop / zoomEff
        let idx = 0
        for (let i = 1; i < tops.length; i++) {
          const top = tops[i]
          if (top === undefined || top > scroll + 1) break
          idx = i
        }
        setPageIdx(idx)
      })
    }
    scroller.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      scroller.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(raf)
    }
  }, [scroller, pages.length, tops, zoomEff])

  // Поиск по текстовому слою движка: совпадение — прямоугольник run'а.
  const matches = useMemo(() => {
    const q = query.trim().toLowerCase()
    if (!q) return []
    return runs.filter((r) => r.text.toLowerCase().includes(q))
  }, [runs, query])

  const goto = useCallback(
    (idx: number, list: TextRun[]) => {
      if (list.length === 0 || !viewer) return
      const i = ((idx % list.length) + list.length) % list.length
      setCurrent(i)
      const run = list[i]
      if (!run) return
      const y = Math.max(0, (tops[run.page] ?? 0) + run.bbox.y - 80)
      viewer.scrollTo(0, y)
    },
    [viewer, tops],
  )

  useEffect(() => {
    setCurrent(0)
    if (matches.length > 0) goto(0, matches)
    // Переход к первому совпадению — только при смене списка совпадений.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [matches])

  const search: SearchApi = {
    query,
    setQuery,
    count: matches.length,
    current: matches.length > 0 ? current + 1 : 0,
    next: () => goto(current + 1, matches),
    prev: () => goto(current - 1, matches),
    clear: () => setQuery(''),
  }

  const handleNavigate = useCallback(
    (id: string) => {
      const item = headings.find((h) => h.id === id)
      if (!item || !viewer) return
      viewer.scrollTo(0, Math.max(0, item.y - 40))
      setSidebarOpen(false)
    },
    [headings, viewer],
  )

  const zoomBy = useCallback((delta: number) => {
    setZoom((z) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, Number((z + delta).toFixed(2)))))
  }, [])

  const resetDemo = useCallback(() => {
    fetch(`${import.meta.env.BASE_URL}demo.docx`)
      .then((r) => r.arrayBuffer())
      .then((buf) => openBuffer(buf, 'Демо-документ'))
      .catch(() => setError('Демо-документ недоступен. Откройте свой файл .docx.'))
  }, [openBuffer])

  // Геометрия оверлея подсветки: в координатах стопки страниц, скроллится
  // вместе с документом; пересчёт — по зуму, совпадениям и ресайзу.
  const padLeft = scroller
    ? Math.max(0, (scroller.clientWidth - stackWidth * zoomEff) / 2)
    : 0
  const stackHeight = pages.length > 0 ? (tops[tops.length - 1] ?? 0) + (pages[pages.length - 1]?.height ?? 0) : 0
  const overlayContent = (
    <div
      style={{
        position: 'absolute',
        left: padLeft,
        top: 0,
        width: stackWidth * zoomEff,
        height: stackHeight * zoomEff,
        pointerEvents: 'none',
      }}
    >
      {matches.map((run, i) => (
        <div
          key={`${run.id}-${i}`}
          className={i === current ? 'search-hit search-hit-current' : 'search-hit'}
          style={{
            position: 'absolute',
            left: run.bbox.x * zoomEff,
            top: ((tops[run.page] ?? 0) + run.bbox.y) * zoomEff,
            width: run.bbox.width * zoomEff,
            height: run.bbox.height * zoomEff,
          }}
        />
      ))}
    </div>
  )

  return (
    <div className="flex h-dvh flex-col bg-white">
      <Toolbar
        docTitle={error ? null : docTitle}
        search={search}
        zoom={zoomEff}
        onZoomIn={() => zoomBy(0.1)}
        onZoomOut={() => zoomBy(-0.1)}
        onZoomReset={() => setZoom(1)}
        onOpenFile={openFile}
        onToggleSidebar={() => setSidebarOpen((v) => !v)}
      />
      <div className="flex min-h-0 flex-1">
        <aside className="hidden w-72 shrink-0 border-r bg-white md:block">
          <Sidebar headings={headings} onNavigate={handleNavigate} />
        </aside>
        <main className="relative min-w-0 flex-1">
          <div
            className="h-full"
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault()
              const file = e.dataTransfer.files?.[0]
              if (file) void openFile(file)
            }}
          >
            <EngineCanvas
              onReady={(v, s, o) => {
                setViewer(v)
                setScroller(s)
                setOverlay(o)
              }}
              onError={setError}
            />
            {overlay && createPortal(overlayContent, overlay)}
            {!docTitle && !busy && !error && (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
                <div className="flex flex-col items-center gap-3 p-6 text-center">
                  <CloudUpload className="h-10 w-10 text-muted-foreground" aria-hidden />
                  <p className="max-w-xs text-sm text-muted-foreground">
                    Перетащите файл .docx сюда или откройте его кнопкой на панели сверху.
                  </p>
                </div>
              </div>
            )}
            {busy && (
              <div className="pointer-events-none absolute inset-x-0 top-3 flex justify-center">
                <span className="rounded-full bg-white/90 px-3 py-1 text-xs text-muted-foreground shadow">
                  Открываю документ…
                </span>
              </div>
            )}
          </div>
          {error && (
            <div className="absolute inset-0 z-20 flex items-center justify-center bg-neutral-100/95 p-4">
              <div className="w-full max-w-md rounded-lg border bg-white p-6 shadow-sm">
                <div className="flex items-start gap-3">
                  <TriangleAlert className="mt-0.5 h-5 w-5 shrink-0 text-destructive" aria-hidden />
                  <div className="space-y-3">
                    <p className="text-sm leading-relaxed">{error}</p>
                    <Button variant="outline" size="sm" onClick={resetDemo}>
                      Вернуться к демо-документу
                    </Button>
                  </div>
                </div>
              </div>
            </div>
          )}
          {pages.length > 0 && !error && (
            <div className="pointer-events-none absolute bottom-3 right-4 rounded-full bg-white/90 px-3 py-1 text-xs tabular-nums text-muted-foreground shadow">
              {pageIdx + 1} / {pages.length}
            </div>
          )}
          {missingFonts.length > 0 && !error && (
            <div
              className="pointer-events-none absolute bottom-3 left-4 max-w-[70%] truncate rounded-full bg-white/90 px-3 py-1 text-xs text-muted-foreground shadow"
              title={`Движок заменил эти семейства встроенными: ${missingFonts.join(', ')}`}
            >
              Замена шрифтов: {missingFonts.join(', ')}
            </div>
          )}
        </main>
      </div>

      {sidebarOpen && (
        <div
          className="fixed inset-0 z-40 bg-black/30 md:hidden"
          role="presentation"
          onClick={() => setSidebarOpen(false)}
        >
          <div
            className="h-full w-72 bg-white shadow-xl"
            role="dialog"
            aria-label="Оглавление"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex h-11 items-center justify-between border-b px-3">
              <span className="text-sm font-semibold">Оглавление</span>
              <button
                type="button"
                className="flex h-9 w-9 items-center justify-center rounded hover:bg-accent"
                onClick={() => setSidebarOpen(false)}
                aria-label="Закрыть оглавление"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="h-[calc(100%-2.75rem)]">
              <Sidebar headings={headings} onNavigate={handleNavigate} />
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
