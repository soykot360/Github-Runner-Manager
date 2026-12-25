import { useCallback, useEffect, useId, useState, type ComponentProps, type ReactNode, useLayoutEffect, useRef } from 'react';
import { ComboBox, InlineLoading, InlineNotification, Modal, Tag, TextInput as CarbonTextInput } from '@carbon/react';
import { Events } from '@wailsio/runtime';
import { createPortal } from 'react-dom';
import { watchFinished, type RunnerTarget, type SetupStep } from './backend';

export function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function ErrorNotice({ error, title = 'Operation failed' }: { error: string; title?: string }) {
  const box = useRef<HTMLDivElement>(null);
  // A long dialog would otherwise show it below what fits, with nothing that says so.
  useEffect(() => { if (error && box.current?.closest('[role=dialog]')) box.current.scrollIntoView({ block: 'nearest' }); }, [error]);
  return error ? <div ref={box}><InlineNotification kind="error" title={title} subtitle={error} hideCloseButton lowContrast /></div> : null;
}

// Shows two lines of a long value, and the rest on request, so one cell can't stretch its row.
export function LongText({ children, className = '' }: { children: ReactNode; className?: string }) {
  const body = useRef<HTMLSpanElement>(null);
  const [open, setOpen] = useState(false);
  const [cut, setCut] = useState(false);
  useLayoutEffect(() => {
    const element = body.current;
    if (!element || open) return;
    const measure = () => setCut(element.scrollHeight > element.clientHeight + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [children, open]);
  return <span className={'long-text ' + className}>
    <span ref={body} className={open ? undefined : 'long-text__cut'}>{children}</span>
    {(cut || open) && <button type="button" className="link-button long-text__more" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Show less' : 'Show all'}</button>}
  </span>;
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

// Names, addresses and paths: the web view must not suggest earlier entries or correct them.
export function TextInput(props: ComponentProps<typeof CarbonTextInput>) {
  return <CarbonTextInput autoComplete="off" autoCorrect="off" autoCapitalize="none" spellCheck={false} {...props} />;
}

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
    // Carbon also reports a selection this app changed itself, such as by typing another target below.
    selectedItem={selected} onChange={({ selectedItem }) => { if (selectedItem?.name !== selected?.name) onChange(selectedItem?.name ?? ''); }}
    onInputChange={(text) => { setQuery(text); if (!text && selected) onChange(''); /* else the old choice comes back on leaving the field */ }}
    placeholder={loading ? 'Loading…' : 'Search by owner or name'} helperText={helper} />;
}

const stepTitles: Record<string, string> = {
  user: 'Operating-system user', directories: 'Runner and work folders', package: 'Verified runner package',
  dependencies: 'Runner libraries', folders: 'Extra folder access', docker: 'Docker access', register: 'GitHub registration',
  service: 'Service', verify: 'Checks as the runner user',
  isolation: 'Login and network limits', rename: 'Rename', wait: 'Running job', clean: 'Work folder', 'remove: isolation': 'Login and network limits',
  'remove: stop service': 'Stop and uninstall the service', 'remove: unregister': 'Remove from GitHub',
  'remove: docker access': 'Revoke Docker access', 'remove: folder access': 'Revoke folder access',
  'remove: runner files': 'Delete runner files', 'remove: workspace': 'Work folder', 'remove: user': 'Runner user',
};
const statusText: Record<SetupStep['status'], string> = {
  pending: 'Waiting', running: 'In progress', done: 'Done', failed: 'Failed', cancelled: 'Stopped', skipped: 'Skipped',
};
const statusTag: Record<SetupStep['status'], 'gray' | 'blue' | 'green' | 'red' | 'magenta' | 'cool-gray'> = {
  pending: 'gray', running: 'blue', done: 'green', failed: 'red', cancelled: 'magenta', skipped: 'cool-gray',
};

// The GitHub page where a runner's registration or removal token is copied.
export function settingsURL(target: RunnerTarget) {
  return 'https://github.com/' + (target.scope === 'org' ? 'organizations/' + target.name : target.name) + '/settings/actions/runners';
}

// Follows runner:progress events for one runner while an operation runs.
export function useProgress(runner: string) {
  const [steps, setSteps] = useState<SetupStep[]>([]);
  useEffect(() => Events.On('runner:progress', (event: {data: {runner: string; step: SetupStep}}) => {
    if (event.data?.runner !== runner) return;
    setSteps((current) => {
      const index = current.findIndex((step) => step.name === event.data.step.name);
      return index < 0 ? [...current, event.data.step] : current.map((step, i) => i === index ? event.data.step : step);
    });
  }), [runner]);
  return [steps, setSteps] as const;
}

export function StepList({ steps, label }: { steps: SetupStep[]; label: string }) {
  return <ol className="step-list" aria-label={label} aria-live="polite">
    {steps.map((step) => <li key={step.name}>
      <Tag size="sm" type={statusTag[step.status]}>{statusText[step.status]}</Tag>
      <span><strong>{stepTitles[step.name] ?? step.name}</strong>{step.detail && <span className="step-detail">{step.detail}</span>}</span>
    </li>)}
  </ol>;
}

// One operation at a time per panel, with its error.
// Refreshes the section on screen after every change, and again while services and GitHub catch up with it.
export function useAfterChange(refresh: () => void) {
  const latest = useRef(refresh);
  useEffect(() => { latest.current = refresh; });
  useEffect(() => {
    let timers: number[] = [];
    const stop = () => timers.forEach((timer) => window.clearTimeout(timer));
    const unwatch = watchFinished(() => { stop(); timers = [0, 3, 10, 25].map((seconds) => window.setTimeout(() => latest.current(), seconds * 1000)); });
    return () => { unwatch(); stop(); };
  }, []);
}

export function useOperation() {
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const running = useRef(false);
  const run = useCallback(async (label: string, action: () => Promise<unknown>) => {
    if (running.current) return false;
    running.current = true;
    setBusy(label);
    setError('');
    try {
      await action();
      return true;
    } catch (failure) {
      setError(message(failure));
      return false;
    } finally {
      running.current = false;
      setBusy('');
    }
  }, []);
  return { busy, error, run, setError };
}

export function Status({ busy, error }: { busy: string; error: string }) {
  return <>
    {busy && <InlineLoading description={busy} />}
    <ErrorNotice error={error} />
  </>;
}
