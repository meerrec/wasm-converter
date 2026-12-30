import { ListTree } from 'lucide-react'

export interface TocEntry {
  id: string
  level: number
  text: string
}

interface SidebarProps {
  headings: TocEntry[]
  onNavigate: (id: string) => void
}

/** Оглавление по заголовкам документа; уровень заголовка — отступ. */
export default function Sidebar({ headings, onNavigate }: SidebarProps) {
  if (headings.length === 0) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 p-4 text-center text-sm text-muted-foreground">
        <ListTree className="h-5 w-5" aria-hidden />
        <p>В документе нет заголовков — оглавление недоступно.</p>
      </div>
    )
  }
  return (
    <nav aria-label="Оглавление" className="h-full overflow-y-auto p-2">
      <ul className="space-y-0.5">
        {headings.map((h) => (
          <li key={h.id}>
            <button
              type="button"
              onClick={() => onNavigate(h.id)}
              style={{ paddingLeft: `${(h.level - 1) * 12 + 8}px` }}
              className="w-full rounded px-2 py-1.5 text-left text-sm leading-snug text-foreground/80 hover:bg-accent hover:text-accent-foreground"
            >
              {h.text || '(пустой заголовок)'}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  )
}
