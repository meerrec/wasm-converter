import { useRef } from 'react'
import { ChevronDown, ChevronUp, FileText, FolderOpen, PanelLeft, Search, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'

export interface SearchApi {
  query: string
  setQuery: (q: string) => void
  count: number
  /** 1-based номер текущего совпадения, 0 если совпадений нет */
  current: number
  next: () => void
  prev: () => void
  clear: () => void
}

interface ToolbarProps {
  docTitle: string | null
  search: SearchApi
  zoom: number
  onZoomIn: () => void
  onZoomOut: () => void
  onZoomReset: () => void
  onOpenFile: (file: File) => void
  onToggleSidebar: () => void
}

export default function Toolbar({
  docTitle,
  search,
  zoom,
  onZoomIn,
  onZoomOut,
  onZoomReset,
  onOpenFile,
  onToggleSidebar,
}: ToolbarProps) {
  const fileRef = useRef<HTMLInputElement>(null)

  return (
    <header className="flex h-12 shrink-0 items-center gap-1 border-b bg-white px-2 sm:gap-2 sm:px-3">
      <Button
        variant="ghost"
        size="icon"
        className="h-9 w-9 shrink-0"
        onClick={onToggleSidebar}
        aria-label="Оглавление"
        title="Оглавление"
      >
        <PanelLeft className="h-4 w-4" />
      </Button>
      <div className="flex min-w-0 shrink-0 items-center gap-2">
        <FileText className="h-5 w-5 shrink-0 text-primary" aria-hidden />
        <span className="hidden text-sm font-semibold tracking-tight sm:inline">Docx Reader</span>
      </div>
      <div className="mx-1 hidden h-6 w-px bg-border sm:mx-2 sm:block" />
      <div className="flex min-w-0 items-center gap-2">
        <Button
          variant="ghost"
          size="sm"
          className="h-9 shrink-0 gap-1.5 px-2"
          onClick={() => fileRef.current?.click()}
        >
          <FolderOpen className="h-4 w-4" />
          <span className="hidden md:inline">Открыть</span>
        </Button>
        <input
          ref={fileRef}
          type="file"
          accept=".docx,application/vnd.openxmlformats-officedocument.wordprocessingml.document"
          className="hidden"
          onChange={(e) => {
            const f = e.target.files?.[0]
            if (f) onOpenFile(f)
            e.target.value = ''
          }}
        />
        <span className="truncate text-sm text-muted-foreground" title={docTitle ?? ''}>
          {docTitle ?? 'Документ не открыт'}
        </span>
      </div>

      <div className="ml-auto flex items-center gap-1 sm:gap-2">
        <div className="relative flex items-center">
          <Search className="pointer-events-none absolute left-2 h-4 w-4 text-muted-foreground" />
          <Input
            value={search.query}
            onChange={(e) => search.setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') search.clear()
              if (e.key === 'Enter') search.next()
            }}
            placeholder="Поиск в тексте"
            aria-label="Поиск в тексте"
            className="h-9 w-36 pl-8 pr-6 sm:w-52 md:w-64"
          />
          {search.query && (
            <button
              type="button"
              className="absolute right-1 flex items-center"
              onClick={search.clear}
              aria-label="Очистить поиск"
            >
              <X className="h-4 w-4 text-muted-foreground hover:text-foreground" />
            </button>
          )}
        </div>
        {search.query && (
          <div className="hidden items-center gap-0.5 sm:flex">
            <span className="w-12 text-center text-xs tabular-nums text-muted-foreground">
              {search.count > 0 ? `${search.current}/${search.count}` : '0/0'}
            </span>
            <Button
              variant="ghost"
              size="icon"
              className="h-9 w-9"
              onClick={search.prev}
              disabled={search.count === 0}
              aria-label="Предыдущее совпадение"
            >
              <ChevronUp className="h-4 w-4" />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              className="h-9 w-9"
              onClick={search.next}
              disabled={search.count === 0}
              aria-label="Следующее совпадение"
            >
              <ChevronDown className="h-4 w-4" />
            </Button>
          </div>
        )}
        <div className="mx-1 hidden h-6 w-px bg-border md:block" />
        <div className="flex items-center gap-0.5">
          <Button
            variant="ghost"
            size="icon"
            className="h-9 w-9"
            onClick={onZoomOut}
            disabled={zoom <= 0.5}
            aria-label="Уменьшить масштаб"
            title="Уменьшить масштаб"
          >
            <span className="text-base leading-none">−</span>
          </Button>
          <button
            type="button"
            onClick={onZoomReset}
            className="h-9 w-12 rounded text-xs tabular-nums text-muted-foreground hover:bg-accent hover:text-accent-foreground"
            title="Вернуть 100%"
          >
            {Math.round(zoom * 100)}%
          </button>
          <Button
            variant="ghost"
            size="icon"
            className="h-9 w-9"
            onClick={onZoomIn}
            disabled={zoom >= 2}
            aria-label="Увеличить масштаб"
            title="Увеличить масштаб"
          >
            <span className="text-base leading-none">+</span>
          </Button>
        </div>
      </div>
    </header>
  )
}
