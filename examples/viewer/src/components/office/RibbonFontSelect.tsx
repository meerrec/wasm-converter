import {
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactElement,
} from 'react';
import { createPortal } from 'react-dom';
import { Icon } from './icons.js';

/** Пункт гарнитуры: в документ уходит `value`, а рисуется подмена `label`. */
export interface RibbonFontOption {
  readonly value: string;
  readonly label: string;
}

interface PopupPosition {
  readonly top?: number;
  readonly bottom?: number;
  readonly left: number;
  readonly minWidth: number;
  readonly maxHeight: number;
}

const TYPEAHEAD_RESET_MS = 700;
const POPUP_MAX_HEIGHT_PX = 280;
const POPUP_MIN_WIDTH_PX = 220;
const VIEWPORT_GUTTER_PX = 8;

/**
 * Select-only combobox ленты с предпросмотром гарнитур.
 *
 * Фокус всегда остаётся на кнопке, активный пункт сообщается через
 * `aria-activedescendant`. Сам список уходит в top-level portal: иначе
 * `overflow-x: auto` тела ленты обрезает раскрытый popup по его высоте.
 */
export function RibbonFontSelect(props: {
  readonly options: readonly RibbonFontOption[];
  readonly value: string;
  readonly ariaLabel: string;
  readonly disabled?: boolean;
  readonly width?: number;
  readonly id?: string;
  readonly loadPreview?: (family: string) => Promise<unknown>;
  readonly onChange: (value: string) => void;
}): ReactElement {
  const reactId = useId();
  const listboxId = `${reactId}-listbox`;
  const optionId = (index: number): string => `${reactId}-option-${index}`;
  const selectedIndex = Math.max(0, props.options.findIndex((option) => option.value === props.value));
  const selected = props.options[selectedIndex] ?? props.options[0];
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(selectedIndex);
  const [popupPosition, setPopupPosition] = useState<PopupPosition | null>(null);
  const rootRef = useRef<HTMLSpanElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const optionRefs = useRef<(HTMLLIElement | null)[]>([]);
  const typeaheadRef = useRef('');
  const typeaheadTimerRef = useRef<number | undefined>(undefined);
  const spaceTypeaheadRef = useRef(false);

  const updatePopupPosition = (): void => {
    const rect = buttonRef.current?.getBoundingClientRect();
    if (rect === undefined) return;
    const minWidth = Math.max(POPUP_MIN_WIDTH_PX, rect.width);
    const left = Math.max(
      VIEWPORT_GUTTER_PX,
      Math.min(rect.left, window.innerWidth - minWidth - VIEWPORT_GUTTER_PX),
    );
    const below = window.innerHeight - rect.bottom - VIEWPORT_GUTTER_PX;
    const above = rect.top - VIEWPORT_GUTTER_PX;
    if (below < POPUP_MAX_HEIGHT_PX && above > below) {
      setPopupPosition({
        bottom: window.innerHeight - rect.top + 2,
        left,
        minWidth,
        maxHeight: Math.max(80, Math.min(POPUP_MAX_HEIGHT_PX, above)),
      });
    } else {
      setPopupPosition({
        top: rect.bottom + 2,
        left,
        minWidth,
        maxHeight: Math.max(80, Math.min(POPUP_MAX_HEIGHT_PX, below)),
      });
    }
  };

  const openList = (index = selectedIndex): void => {
    setActiveIndex(index);
    updatePopupPosition();
    setOpen(true);
  };

  const closeList = (restoreFocus = false): void => {
    setOpen(false);
    setActiveIndex(selectedIndex);
    typeaheadRef.current = '';
    spaceTypeaheadRef.current = false;
    if (restoreFocus) buttonRef.current?.focus();
  };

  const choose = (index: number): void => {
    const option = props.options[index];
    if (option === undefined) return;
    props.onChange(option.value);
    closeList(true);
  };

  const findTypeahead = (query: string, start: number): number => {
    const folded = query.toLocaleLowerCase();
    for (let offset = 0; offset < props.options.length; offset += 1) {
      const index = (start + offset + props.options.length) % props.options.length;
      const option = props.options[index];
      if (option === undefined) continue;
      if (
        option.label.toLocaleLowerCase().startsWith(folded) ||
        option.value.toLocaleLowerCase().startsWith(folded)
      ) {
        return index;
      }
    }
    return -1;
  };

  const typeahead = (key: string): void => {
    const query = `${typeaheadRef.current}${key}`.toLocaleLowerCase();
    typeaheadRef.current = query;
    window.clearTimeout(typeaheadTimerRef.current);
    typeaheadTimerRef.current = window.setTimeout(() => {
      typeaheadRef.current = '';
    }, TYPEAHEAD_RESET_MS);
    // Один символ циклит совпадения (в том числе два DejaVu Sans), а набранный
    // префикс удерживает текущий пункт, пока следующий символ его не уточнит.
    const start = query.length === 1 && open ? activeIndex + 1 : activeIndex;
    const found = findTypeahead(query, start);
    if (found < 0) return;
    if (!open) openList(found);
    else setActiveIndex(found);
  };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLButtonElement>): void => {
    if (props.disabled === true) return;
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        if (!open) openList(selectedIndex);
        else setActiveIndex(Math.min(props.options.length - 1, activeIndex + 1));
        return;
      case 'ArrowUp':
        event.preventDefault();
        if (!open) openList(selectedIndex);
        else setActiveIndex(Math.max(0, activeIndex - 1));
        return;
      case 'Home':
        if (!open) return;
        event.preventDefault();
        setActiveIndex(0);
        return;
      case 'End':
        if (!open) return;
        event.preventDefault();
        setActiveIndex(props.options.length - 1);
        return;
      case 'Enter':
        event.preventDefault();
        if (open) choose(activeIndex);
        else openList();
        return;
      case ' ':
        // Space обычно выбирает на keyup, как у нативной кнопки. Внутри
        // незавершённого typeahead он остаётся символом («DejaVu Sans»),
        // иначе имена из нескольких слов невозможно набрать целиком.
        event.preventDefault();
        if (
          open &&
          typeaheadRef.current !== '' &&
          findTypeahead(`${typeaheadRef.current} `, activeIndex) >= 0
        ) {
          spaceTypeaheadRef.current = true;
          typeahead(' ');
        }
        return;
      case 'Escape':
        if (!open) return;
        event.preventDefault();
        event.stopPropagation();
        closeList(true);
        return;
      case 'Tab':
        if (open) closeList();
        return;
      default:
        if (event.key.length === 1 && !event.altKey && !event.ctrlKey && !event.metaKey) {
          event.preventDefault();
          typeahead(event.key);
        }
    }
  };

  const onKeyUp = (event: ReactKeyboardEvent<HTMLButtonElement>): void => {
    if (event.key !== ' ' || props.disabled === true) return;
    event.preventDefault();
    if (spaceTypeaheadRef.current) {
      spaceTypeaheadRef.current = false;
      return;
    }
    if (open) choose(activeIndex);
    else openList();
  };

  useEffect(() => {
    if (!open) return undefined;
    const onPointerDown = (event: PointerEvent): void => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (rootRef.current?.contains(target) === true || listRef.current?.contains(target) === true) return;
      closeList();
    };
    const onResizeOrScroll = (): void => updatePopupPosition();
    document.addEventListener('pointerdown', onPointerDown);
    window.addEventListener('resize', onResizeOrScroll);
    window.addEventListener('scroll', onResizeOrScroll, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('resize', onResizeOrScroll);
      window.removeEventListener('scroll', onResizeOrScroll, true);
    };
  }, [open, selectedIndex]);

  useEffect(() => {
    if (!open) return;
    optionRefs.current[activeIndex]?.scrollIntoView({ block: 'nearest' });
  }, [activeIndex, open]);

  useEffect(() => {
    if (props.loadPreview === undefined || selected === undefined) return;
    const loadPreview = props.loadPreview;
    // Закрытый контрол тоже обязан показать настоящую гарнитуру, а не ждать
    // первого открытия popup. Полный набор по-прежнему грузится лишь по открытию.
    void loadPreview(selected.label).catch(() => undefined);
  }, [props.loadPreview, selected]);

  useEffect(() => {
    if (!open || props.loadPreview === undefined) return;
    const loadPreview = props.loadPreview;
    for (const option of props.options) {
      // Ошибка сети не роняет список. Сам загрузчик выбрасывает неудачный
      // Promise из кэша, поэтому следующее открытие повторит только её.
      void loadPreview(option.label).catch(() => undefined);
    }
  }, [open, props.loadPreview, props.options]);

  useEffect(() => () => window.clearTimeout(typeaheadTimerRef.current), []);

  const rootStyle: CSSProperties | undefined = props.width === undefined
    ? undefined
    : { width: `${props.width}px` };
  const popupStyle: CSSProperties | undefined = popupPosition === null
    ? undefined
    : {
        ...(popupPosition.top === undefined ? {} : { top: popupPosition.top }),
        ...(popupPosition.bottom === undefined ? {} : { bottom: popupPosition.bottom }),
        left: popupPosition.left,
        minWidth: popupPosition.minWidth,
        maxHeight: popupPosition.maxHeight,
      };

  return (
    <span
      ref={rootRef}
      className={`ofc-font-select${open ? ' ofc-font-select--open' : ''}`}
      style={rootStyle}
    >
      <button
        ref={buttonRef}
        id={props.id}
        type="button"
        role="combobox"
        className="ofc-font-select__trigger"
        aria-label={props.ariaLabel}
        title={props.ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        aria-activedescendant={open ? optionId(activeIndex) : undefined}
        data-value={selected?.value ?? ''}
        disabled={props.disabled === true}
        onClick={() => {
          if (open) closeList();
          else openList();
        }}
        onKeyDown={onKeyDown}
        onKeyUp={onKeyUp}
        onBlur={(event) => {
          const next = event.relatedTarget;
          if (next instanceof Node && listRef.current?.contains(next) === true) return;
          if (open) closeList();
        }}
      >
        <span
          className="ofc-font-select__value"
          style={selected === undefined ? undefined : { fontFamily: selected.label }}
        >
          {selected?.label ?? ''}
        </span>
        <Icon name="chevron-down" size={12} />
      </button>
      {open
        ? createPortal(
            <ul
              ref={listRef}
              id={listboxId}
              className="ofc-font-select__listbox"
              role="listbox"
              aria-label={props.ariaLabel}
              style={popupStyle}
            >
              {props.options.map((option, index) => (
                <li
                  ref={(node) => {
                    optionRefs.current[index] = node;
                  }}
                  id={optionId(index)}
                  key={option.value}
                  className={`ofc-font-select__option${index === activeIndex ? ' ofc-font-select__option--active' : ''}`}
                  role="option"
                  aria-selected={option.value === props.value}
                  data-value={option.value}
                  style={{ fontFamily: option.label }}
                  onPointerDown={(event) => {
                    // Пункт не забирает фокус: active descendant должен остаться
                    // связанным с combobox до самого выбора.
                    event.preventDefault();
                  }}
                  onPointerMove={() => {
                    if (index !== activeIndex) setActiveIndex(index);
                  }}
                  onClick={() => choose(index)}
                >
                  {option.label}
                </li>
              ))}
            </ul>,
            document.body,
          )
        : null}
    </span>
  );
}
