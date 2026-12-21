import { useEffect, useId, useState, type ComponentProps, type ReactNode, useLayoutEffect, useRef } from 'react';
import { ComboBox, InlineNotification, Modal, Tag } from '@carbon/react';
import { createPortal } from 'react-dom';

export function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function ErrorNotice({ error, title = 'Operation failed' }: { error: string; title?: string }) {
  return error ? <InlineNotification kind="error" title={title} subtitle={error} hideCloseButton lowContrast /> : null;
}

export function EmptyState({ title, children }: { title: string; children?: ReactNode }) {
  const id = useId();
  return <section className="empty-state" aria-labelledby={id}><h2 id={id} className="empty">{title}</h2>{children}</section>;
}

// The control a dialog returns focus to. A menu item stands for its menu button. WebKit does not focus
// buttons on click, so the last pressed control is used when nothing has focus.
function control(element: Element | null) {
  return element?.closest('.cds--menu') ? document.querySelector('.cds--menu-button__trigger--open') : element;
}

let lastPressed: Element | null = null;
document.addEventListener('pointerdown', (event) => {
  lastPressed = control(event.target instanceof Element ? event.target.closest('button, a, input, select, [tabindex]') : null);
}, true);

let lastOpener: Element | null = null;
let openDialogs = 0;
let toHeading = false;

// Call before closing a dialog whose action moves the user elsewhere: focus goes to the page heading.
export function returnFocusToHeading() {
  toHeading = true;
}

// A Carbon modal mounted only while open. It renders on <body> and makes the application inert behind it,
// so no engine can tab to background controls, and gives focus back to the control that opened it
// (the first dialog's opener when one dialog replaces another).
export function Dialog(props: Omit<ComponentProps<typeof Modal>, 'open'>) {
  const [opener] = useState(() => {
    const active = document.activeElement;
    if (active?.closest('.cds--modal')) return lastOpener;
    lastOpener = !active || active === document.body ? lastPressed : control(active);
    lastPressed = null;
    return lastOpener;
  });
  useEffect(() => {
    openDialogs++;
    document.getElementById('root')?.setAttribute('inert', '');
    return () => {
      if (--openDialogs) return;
      document.getElementById('root')?.removeAttribute('inert');
      requestAnimationFrame(() => {
        if (openDialogs) return;
        // A removed or (while saving) disabled opener cannot take focus; the page heading can.
        const usable = !toHeading && opener instanceof HTMLElement && opener.isConnected && !opener.matches(':disabled');
        toHeading = false;
        (usable ? opener : document.querySelector<HTMLElement>('main h1'))?.focus();
      });
    };
  }, [opener]);
  // Carbon names a dialog after its small label (here the target) when one is set; the heading says
  // what the dialog does, so it is the name and the label describes it.
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current?.querySelector('[role="dialog"]');
    const heading = ref.current?.querySelector('.cds--modal-header__heading');
    const label = ref.current?.querySelector('.cds--modal-header__label');
    if (!dialog || !heading?.id || !label?.id) return;
    dialog.setAttribute('aria-labelledby', heading.id);
    dialog.setAttribute('aria-describedby', label.id);
  });
  // Passive dialogs would otherwise focus the Close button, whose tooltip swallows the first Escape.
  return createPortal(props.passiveModal
    ? <Modal ref={ref} open {...props}><div className="dialog-body" tabIndex={-1} data-modal-primary-focus>{props.children}</div></Modal>
    : <Modal ref={ref} open {...props} />, document.body);
}

export type Resource = { name: string; private?: boolean };

const shownLimit = 100;

function ResourceOption(resource: Resource | null) {
  if (!resource) return null;
  const slash = resource.name.lastIndexOf('/');
  return <span className="resource-option">
    <span className="resource-option__name">
      {slash > 0 && <span className="resource-option__owner">{resource.name.slice(0, slash + 1)}</span>}
      {resource.name.slice(slash + 1)}
    </span>
    {resource.private !== undefined && <Tag size="sm" type={resource.private ? 'gray' : 'cool-gray'}>{resource.private ? 'Private' : 'Public'}</Tag>}
  </span>;
}

// Searchable picker for repositories and organizations. Matching is case-insensitive over the full
// owner/name, and at most shownLimit options are rendered so large inventories stay fast.
export function ResourcePicker({ id, label, kind, resources, loading, value, onChange }: {
  id: string; label: string; kind: string; resources: Resource[]; loading: boolean; value: string; onChange: (value: string) => void;
}) {
  const [query, setQuery] = useState('');
  const selected = resources.find((resource) => resource.name === value) ?? null;
  const needle = selected && query === selected.name ? '' : query.trim().toLowerCase();
  const matches = needle ? resources.filter((resource) => resource.name.toLowerCase().includes(needle)) : resources;
  const helper = loading ? `Loading ${kind}…`
    : selected ? `Selected ${selected.name}`
    : !resources.length ? `No ${kind} found for this account. Enter a target manually instead.`
      : matches.length > shownLimit ? `Showing ${shownLimit} of ${matches.length.toLocaleString()} matches. Type to narrow the list.`
        : `${matches.length.toLocaleString()} of ${resources.length.toLocaleString()} ${kind}`;
  return <ComboBox<Resource> id={id} className="resource-picker" titleText={label} autoAlign items={matches.slice(0, shownLimit)}
    itemToString={(resource) => resource?.name ?? ''} itemToElement={ResourceOption}
    selectedItem={selected} onChange={({ selectedItem }) => onChange(selectedItem?.name ?? '')}
    onInputChange={setQuery}
    placeholder={loading ? 'Loading…' : 'Search by owner or name'} helperText={helper} />;
}
