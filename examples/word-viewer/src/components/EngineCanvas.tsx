import { useEffect, useRef } from 'react'
import { createDocxViewer } from '@meerrec/core'
import type { DocxViewerHandle } from '@meerrec/core'
import {
  docxWasmBinaryUrl,
  docxWasmModuleUrl,
  docxWorkerUrl,
  mainWasmBinaryUrl,
} from '@/engine/urls'

interface EngineCanvasProps {
  onReady: (viewer: DocxViewerHandle, scroller: HTMLElement, overlay: HTMLElement) => void
  onError: (message: string) => void
}

/**
 * Хост собственного движка doc-converter: вьюер строит внутри scroller
 * с распоркой и canvas. Поверх canvas добавляем абсолютный overlay —
 * в него React порталом кладёт подсветки поиска в координатах стопки
 * страниц, поэтому прокручивать его отдельно не нужно.
 */
export default function EngineCanvas({ onReady, onError }: EngineCanvasProps) {
  const hostRef = useRef<HTMLDivElement>(null)
  const readyRef = useRef(onReady)
  const errorRef = useRef(onError)
  readyRef.current = onReady
  errorRef.current = onError

  useEffect(() => {
    let cancelled = false
    let handle: DocxViewerHandle | null = null
    let overlay: HTMLElement | null = null
    createDocxViewer(hostRef.current as HTMLElement, {
      workerUrl: docxWorkerUrl,
      wasmUrl: mainWasmBinaryUrl,
      docxWasm: { module: docxWasmModuleUrl, binary: docxWasmBinaryUrl },
    })
      .then((viewer) => {
        if (cancelled) {
          viewer.destroy()
          return
        }
        handle = viewer
        const scroller = hostRef.current?.firstElementChild
        if (!(scroller instanceof HTMLElement)) {
          errorRef.current('Движок не создал область прокрутки.')
          return
        }
        overlay = document.createElement('div')
        overlay.className = 'doc-search-overlay'
        scroller.append(overlay)
        readyRef.current(viewer, scroller, overlay)
      })
      .catch((e: unknown) => {
        errorRef.current(
          `Не удалось запустить движок: ${e instanceof Error ? e.message : String(e)}`,
        )
      })
    return () => {
      cancelled = true
      overlay?.remove()
      handle?.destroy()
    }
  }, [])

  return <div ref={hostRef} className="h-full w-full bg-neutral-100" data-testid="engine-host" />
}
