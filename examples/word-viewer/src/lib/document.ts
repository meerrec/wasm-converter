import type { PageInfo, TextRun } from '@meerrec/core'

/** Зазор между страницами — DEFAULT_PAGE_GAP вьюера движка. */
export const PAGE_GAP = 16

export interface TocItem {
  id: string
  level: number
  text: string
  page: number
  /** Верх заголовка в пикселях раскладки от начала стопки страниц. */
  y: number
}

/** Верх каждой страницы в пикселях раскладки — как layoutStack вьюера. */
export function pageTops(pages: PageInfo[]): number[] {
  const tops: number[] = []
  let y = 0
  for (const p of pages) {
    tops.push(y)
    y += p.height + PAGE_GAP
  }
  return tops
}

/**
 * Оглавление из текстового слоя: движок размечает заголовки
 * (`headingLevel`), абзац заголовка группируем по `nodeId`.
 */
export function buildHeadings(runs: TextRun[], pages: PageInfo[]): TocItem[] {
  const tops = pageTops(pages)
  const byNode = new Map<number, TextRun[]>()
  for (const run of runs) {
    if (run.headingLevel === null) continue
    const list = byNode.get(run.nodeId) ?? []
    list.push(run)
    byNode.set(run.nodeId, list)
  }
  const items: TocItem[] = []
  for (const [nodeId, nodeRuns] of byNode) {
    const first = nodeRuns[0]
    if (!first || first.headingLevel === null) continue
    const text = nodeRuns
      .map((r) => r.text)
      .join('')
      .trim()
    if (!text) continue
    items.push({
      id: `toc-${nodeId}`,
      level: first.headingLevel,
      text,
      page: first.page,
      y: (tops[first.page] ?? 0) + first.bbox.y,
    })
  }
  items.sort((a, b) => a.y - b.y)
  return items
}
