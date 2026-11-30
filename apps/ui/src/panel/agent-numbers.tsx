import { useEffect, useMemo, useState, type ReactElement, type ReactNode } from 'react';
import { useHref, useLocation, useSearchParams } from 'react-router';
import { ArrowDownRightIcon, ArrowUpRightIcon, BoxIcon, CheckIcon, LinkIcon, ListFilterIcon, PlayIcon, PlusIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { type ChartConfig } from '@/components/ui/chart';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Popover, PopoverContent, PopoverDescription, PopoverHeader, PopoverTitle, PopoverTrigger } from '@/components/ui/popover';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { AgentGate, ScopeBadge, ScreenSkeleton, StatTiles, useToolCall, type ToolCall } from './agent';
import { FilterChips } from './filters';
import { formatNumber as formatFigure } from './format';
import { CopyButton } from './ids';
import { notify } from './notify';
import { Page, PageHeader } from './page';
import { Sparkline, StackedBars, chartColor, type BarPoint, type BarSeries } from './stacked-bars';
import { EmptyState, ErrorState, RetryButton } from './states';
import { BreakdownTable, ShareBar, type BreakdownColumn } from './table';
import { RangeSelect, type RangeOption } from './time-window';

/**
 * The deployment's declared numbers, asked for the way an agent asks: the
 * usage dashboard of the workspace blocks (workspace-2) — a header with the
 * cube and the period chosen where the block chooses its period, and a
 * "Copy link" beside them as page-header-5 shows a page's actions; one tile
 * per measure, with the KPI card's sparkline and its comparison with the
 * previous period (card-10); the daily bar chart with its measure toggle and
 * its series legend, the plan card (here: what the cube is), and the
 * breakdown card table with its share column and total row. Whose rows the
 * cube counts for this role is the section-header block's badge
 * (section-header-3) beside the title, in the words Calls and Unanswered use.
 *
 * What is asked is in the URL (`?cube=&m=&by=&grain=&range=&f=`), defaults
 * left out, so a link shows the same numbers; a cube or a member the role is
 * not offered is dropped from it, and said. A breakdown row or a chart's bar
 * narrows the question to its value (`f=status:eq:delivered`), said as a chip.
 *
 * Every number comes from `query_cube`, planned by the engine into one
 * statement under the caller's row filter. The panel adds nothing up: the
 * tiles and the table's total row are a second `query_cube` of the same
 * measures without the grouping, so an average or a distinct count is the
 * engine's, not a sum of the rows above it; the previous period is a third,
 * and a tile's sparkline is the engine's figure per period.
 */

const TITLE = 'Numbers';
const DESCRIPTION =
  'The numbers this deployment declares, computed by the engine under your role. Times are in each cube’s own zone.';

const GRAINS = ['day', 'week', 'month', 'quarter', 'year'] as const;
const NONE = '__none__';
/** The series a chart draws before the rest are folded into one. */
const MAX_SERIES = 5;

/** The period the numbers cover: whole days in the cube's own zone. */
export const NUMBER_RANGES: readonly RangeOption[] = [
  { value: '7d', label: 'Last 7 days', hours: null },
  { value: '30d', label: 'Last 30 days', hours: null },
  { value: '90d', label: 'Last 90 days', hours: null },
  { value: 'mtd', label: 'Month to date', hours: null },
  { value: 'ytd', label: 'Year to date', hours: null },
  { value: 'all', label: 'Everything', hours: null },
];
const EVERYTHING = 'all';

interface CubeSummary {
  name: string;
  base_object: string;
  measures: string[];
  dimensions: string[];
  time_dimensions: string[];
}

interface Member {
  name: string;
  description?: string;
  expression: string;
  type: string;
  time_zone?: string;
}

interface CubeDefinition {
  name: string;
  description?: string;
  base_object: string;
  rows: 'own' | 'shared';
  measures: Member[];
  dimensions: Member[];
  time_dimensions: Member[];
}

interface CubeResult {
  columns: string[];
  rows: Record<string, unknown>[];
  row_count: number;
  truncated: boolean;
}

/** Whole days, as the engine reads a range's bounds: `YYYY-MM-DD`, start inclusive, end exclusive. */
export interface DateWindow {
  start: string;
  end: string;
}

interface Ask {
  cube: string;
  measures: string[];
  dimension: string;
  grain: string;
  /** `dim:op[:value]`, as `query_cube` takes them. */
  filters?: string[];
  window?: DateWindow;
}

/** A measure's value as a tile or a cell prints it: the reader's grouping, at most two decimals. */
export function formatMeasure(value: unknown): string {
  if (value === null || value === undefined || value === '') return '–';
  const number = typeof value === 'number' ? value : Number(value);
  if (Number.isNaN(number)) return String(value);
  return formatFigure(number, { maximumFractionDigits: 2 });
}

/**
 * A period as the chart's axis and the table's first column say it, in the
 * reader's words. The engine names a period by its start as a wall-clock time
 * in the cube's own zone, with no offset; it is read and printed as that wall
 * clock (through UTC on both sides), never moved into the reader's zone,
 * where "Nov 9" could become "Nov 8".
 */
export function formatPeriod(value: unknown, grain: string): string {
  const at = new Date(`${String(value).replace(/Z?$/, 'Z')}`);
  if (Number.isNaN(at.getTime())) return String(value ?? '');
  const options: Intl.DateTimeFormatOptions =
    grain === 'year'
      ? { year: 'numeric', timeZone: 'UTC' }
      : grain === 'month' || grain === 'quarter'
        ? { month: 'short', year: 'numeric', timeZone: 'UTC' }
        : { month: 'short', day: 'numeric', timeZone: 'UTC' };
  return new Intl.DateTimeFormat(undefined, options).format(at);
}

/**
 * Whether a measure's groups add up to its total, so a share of it means
 * something: a sum or a plain count does; an average, a distinct count or a
 * ratio does not (the same order counted in two statuses, say). An unknown
 * expression is not assumed to.
 */
export function addsUp(expression: string | undefined): boolean {
  return /^\s*(sum|count)\s*\(/i.test(expression ?? '') && !/^\s*count\s*\(\s*distinct\b/i.test(expression ?? '');
}

/** A calendar day as the engine takes a range's bound: the reader's `YYYY-MM-DD`. */
function day(at: Date): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}`;
}

/**
 * The days a range covers, up to and including `today`, and the same number
 * of days before them (the previous period a tile compares with); `undefined`
 * for everything. Days are the reader's calendar days, read by the engine in
 * the cube's own zone.
 */
export function dateWindow(range: string, today: Date = new Date()): { current: DateWindow; previous: DateWindow; days: number } | undefined {
  const end = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  const back = (date: Date, days: number) => new Date(date.getFullYear(), date.getMonth(), date.getDate() - days);
  const start =
    range === '7d'
      ? back(end, 7)
      : range === '30d'
        ? back(end, 30)
        : range === '90d'
          ? back(end, 90)
          : range === 'mtd'
            ? new Date(today.getFullYear(), today.getMonth(), 1)
            : range === 'ytd'
              ? new Date(today.getFullYear(), 0, 1)
              : undefined;
  if (!start) return undefined;
  const days = Math.round((end.getTime() - start.getTime()) / 86_400_000);
  return { current: { start: day(start), end: day(end) }, previous: { start: day(back(start, days)), end: day(start) }, days };
}

/** The arguments of `query_cube` for what was asked: grouped, or the grand total. */
export function queryArguments(ask: Ask, cube: CubeSummary, grouped: boolean): Record<string, unknown> {
  const args: Record<string, unknown> = { cube: ask.cube, measures: ask.measures };
  const time = cube.time_dimensions[0];
  const window = time ? ask.window : undefined;
  // The window as the totals count it: two filters on the time dimension,
  // compared in its own zone, so the tiles count the days the chart draws.
  const bounded = window && time ? [`${time}:gte:${window.start}`, `${time}:lt:${window.end}`] : [];
  if (!grouped) {
    const filters = [...(ask.filters ?? []), ...bounded];
    if (filters.length) args.filters = filters;
    return args;
  }
  if (ask.dimension !== NONE) args.dimensions = [ask.dimension];
  if (time && ask.grain !== NONE) {
    args.time_dimension = window ? `${time}:${ask.grain}:${window.start},${window.end}` : `${time}:${ask.grain}`;
    if (ask.filters?.length) args.filters = ask.filters;
    // The newest periods first, so a cube with more groups than the engine
    // returns shows the latest of them rather than the oldest; `inOrder`
    // puts them back in time order for the chart and the table.
    args.order_by = [`${time}:desc`];
  } else {
    const filters = [...(ask.filters ?? []), ...bounded];
    if (filters.length) args.filters = filters;
    // A genuine top-N: the biggest groups first.
    if (ask.dimension !== NONE) args.order_by = [`${ask.measures[0]}:desc`];
  }
  return args;
}

/** The filter that narrows a cube to one value of a dimension: `eq`, or `is_null` for no value. */
export function valueFilter(dimension: string, value: unknown): string {
  return value === null || value === undefined ? `${dimension}:is_null` : `${dimension}:eq:${String(value)}`;
}

/** A filter as its chip says it: "status = delivered", "status is empty". */
function filterWords(filter: string): { dimension: string; value: string } {
  const [dimension = '', operator = '', ...rest] = filter.split(':');
  if (operator === 'is_null') return { dimension, value: 'is empty' };
  if (operator === 'eq') return { dimension, value: `= ${rest.join(':')}` };
  return { dimension, value: `${operator} ${rest.join(':')}`.trim() };
}

/** What the URL asks of a cube, the cube's own defaults where it says nothing, and what it named that the cube does not offer. */
export function askOf(search: URLSearchParams, cube: CubeSummary): { ask: Ask; range: string; dropped: string[] } {
  const dropped: string[] = [];
  const named = (search.get('m') ?? '').split(',').filter(Boolean);
  const measures = named.filter((name) => cube.measures.includes(name));
  dropped.push(...named.filter((name) => !cube.measures.includes(name)));
  const by = search.get('by');
  const dimension = by === null ? (cube.dimensions[0] ?? NONE) : by === '' ? NONE : cube.dimensions.includes(by) ? by : NONE;
  if (by && !cube.dimensions.includes(by)) dropped.push(by);
  const grainAsked = search.get('grain');
  const grain = !cube.time_dimensions.length
    ? NONE
    : grainAsked === null
      ? 'day'
      : grainAsked === EVERYTHING
        ? NONE
        : (GRAINS as readonly string[]).includes(grainAsked)
          ? grainAsked
          : 'day';
  const members = [...cube.dimensions, ...cube.time_dimensions];
  const filters = search.getAll('f').filter((filter) => {
    const known = members.includes(filter.split(':')[0] ?? '');
    if (!known) dropped.push(filter.split(':')[0] ?? filter);
    return known;
  });
  const rangeAsked = search.get('range');
  const range = cube.time_dimensions.length && rangeAsked && NUMBER_RANGES.some((option) => option.value === rangeAsked) ? rangeAsked : EVERYTHING;
  return {
    ask: { cube: cube.name, measures: measures.length ? measures : cube.measures.slice(0, 4), dimension, grain, filters },
    range,
    dropped,
  };
}

/** The URL for `ask` over `range`, the cube's defaults left out. */
function writeAsk(current: URLSearchParams, ask: Ask, range: string, cube: CubeSummary): URLSearchParams {
  const next = new URLSearchParams(current);
  const defaults = cube.measures.slice(0, 4);
  if (ask.measures.join(',') === defaults.join(',')) next.delete('m');
  else next.set('m', ask.measures.join(','));
  const defaultDimension = cube.dimensions[0] ?? NONE;
  if (ask.dimension === defaultDimension) next.delete('by');
  else next.set('by', ask.dimension === NONE ? '' : ask.dimension);
  const defaultGrain = cube.time_dimensions.length ? 'day' : NONE;
  if (ask.grain === defaultGrain) next.delete('grain');
  else next.set('grain', ask.grain === NONE ? EVERYTHING : ask.grain);
  next.delete('f');
  for (const filter of ask.filters ?? []) next.append('f', filter);
  if (range === EVERYTHING) next.delete('range');
  else next.set('range', range);
  return next;
}

export function NumbersScreen(): ReactElement {
  return (
    <AgentGate screen="numbers" title={TITLE} description={DESCRIPTION} testId="agent-numbers">
      {() => <Numbers />}
    </AgentGate>
  );
}

/** "Copy link": the page as it is asked, to share — the shared copy button, with its words. */
function CopyLinkButton(): ReactElement {
  const location = useLocation();
  const href = useHref({ pathname: location.pathname, search: location.search });
  return (
    <CopyButton
      value={new URL(href, window.location.origin).toString()}
      text="Copy link"
      label="Copy a link that opens these numbers, asked the same way"
      icon={LinkIcon}
      testId="numbers-copy-link"
    />
  );
}

function Numbers(): ReactElement {
  const cubes = useToolCall<{ cubes: CubeSummary[] }>('list_cubes', {});
  const [search, setSearch] = useSearchParams();
  const list = cubes.status === 'ready' ? cubes.data.cubes : [];
  const asked = search.get('cube');
  const cube = list.find((entry) => entry.name === asked) ?? list[0];
  // Asked here, not in the cube's body: whose rows it counts is the header's badge.
  const definition = useToolCall<CubeDefinition>('describe_cube', cube ? { name: cube.name } : null);
  const described = definition.status === 'ready' && definition.data.name === cube?.name ? definition.data : null;
  const unknownCube = cubes.status === 'ready' && asked !== null && !list.some((entry) => entry.name === asked);
  useEffect(() => {
    if (!unknownCube) return;
    notify.info('That cube is not offered to your role', 'The first cube you may ask is shown instead.');
    setSearch(
      (current) => {
        const next = new URLSearchParams(current);
        for (const name of ['cube', 'm', 'by', 'grain', 'f']) next.delete(name);
        return next;
      },
      { replace: true },
    );
  }, [unknownCube, setSearch]);
  const choose = (name: string) =>
    setSearch(
      (current) => {
        const next = new URLSearchParams(current);
        if (name === list[0]?.name) next.delete('cube');
        else next.set('cube', name);
        // Another cube's members mean nothing here; the period stays.
        for (const key of ['m', 'by', 'grain', 'f']) next.delete(key);
        return next;
      },
      { replace: true },
    );

  return (
    <Page testId="agent-numbers">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        badge={described ? <ScopeBadge rows={described.rows} testId="numbers-whose" /> : null}
        actions={
          list.length > 0 && cube ? (
            <>
              <Select
                value={cube.name}
                onValueChange={(value) => value && choose(String(value))}
                items={list.map((entry) => ({ value: entry.name, label: entry.name }))}
              >
                <SelectTrigger aria-label="Cube" className="w-full sm:w-56" data-testid="numbers-cube">
                  <BoxIcon className="text-muted-foreground" />
                  <SelectValue className="flex-1 font-mono" />
                </SelectTrigger>
                <SelectContent>
                  {list.map((entry) => (
                    <SelectItem key={entry.name} value={entry.name} className="font-mono">
                      {entry.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {cube.time_dimensions.length ? <PeriodSelect cube={cube} /> : null}
              <CopyLinkButton />
            </>
          ) : null
        }
      />
      {cubes.status === 'failed' ? (
        <ErrorState
          title="The cubes could not be listed"
          description={cubes.message}
          action={<RetryButton onRetry={cubes.reload} />}
        />
      ) : cubes.status !== 'ready' || unknownCube ? (
        // A link naming a cube the role is not offered: its members mean
        // nothing in the first cube, so that cube waits until the address is
        // cleared rather than call them "not offered" a second time.
        <ScreenSkeleton rows={4} />
      ) : !cube ? (
        <EmptyState
          testId="numbers-empty"
          title="No number is declared for your role"
          description="A cube in cubes.yaml beside the metadata names the measures of one table and the roles that may ask for them."
          items={[
            {
              icon: BoxIcon,
              title: 'A cube is declared, not written',
              description: 'Measures, dimensions and time dimensions over one table; no SQL.',
            },
          ]}
        />
      ) : (
        <Cube key={cube.name} cube={cube} definition={definition} />
      )}
    </Page>
  );
}

/** The period, workspace-2's period select: a new one is asked at once. */
function PeriodSelect({ cube }: { cube: CubeSummary }): ReactElement {
  const [search, setSearch] = useSearchParams();
  const { range } = askOf(search, cube);
  return (
    <RangeSelect
      value={range}
      ranges={NUMBER_RANGES}
      onChange={(next) =>
        setSearch(
          (current) => {
            const updated = new URLSearchParams(current);
            if (next === EVERYTHING) updated.delete('range');
            else updated.set('range', next);
            return updated;
          },
          { replace: true },
        )
      }
      testId="numbers-range"
    />
  );
}

/** A tile's comparison with the period before: "▲ 12% vs previous 30 days", in words a person reads. */
function Comparison({ current, previous, days }: { current: unknown; previous: unknown; days: number }): ReactElement {
  const now = Number(current ?? 0);
  const before = Number(previous ?? 0);
  const previousDays = `previous ${formatFigure(days)} ${days === 1 ? 'day' : 'days'}`;
  const against = `vs ${previousDays}`;
  if (Number.isNaN(now) || Number.isNaN(before)) return <span>–</span>;
  // No share of nothing: a change from zero is said, not divided.
  if (before === 0) return <span data-testid="numbers-comparison">{now === 0 ? `No change ${against}` : `None in the ${previousDays}`}</span>;
  const change = (now - before) / Math.abs(before);
  const Icon = change >= 0 ? ArrowUpRightIcon : ArrowDownRightIcon;
  return (
    <span className="flex items-center gap-1 text-foreground" data-testid="numbers-comparison">
      <Icon className="size-3.5 shrink-0" aria-hidden="true" />
      <span className="sr-only">{change >= 0 ? 'Up' : 'Down'}</span>
      {formatFigure(Math.abs(change) * 100, { maximumFractionDigits: 1 })}%
      <span className="text-muted-foreground">{against}</span>
    </span>
  );
}

function Cube({ cube, definition }: { cube: CubeSummary; definition: ToolCall<CubeDefinition> }): ReactElement {
  const [search, setSearch] = useSearchParams();
  const { ask: fromUrl, range, dropped } = askOf(search, cube);
  const [today] = useState(() => new Date());
  const period = dateWindow(range, today);
  const asked: Ask = { ...fromUrl, ...(period ? { window: period.current } : {}) };
  const askedKey = JSON.stringify(fromUrl);
  const [draft, setDraft] = useState<Ask>(fromUrl);
  // A link, Back or a drill-down changes what is asked: the form follows it.
  useEffect(() => setDraft(JSON.parse(askedKey) as Ask), [askedKey]);
  const droppedKey = dropped.join(',');
  useEffect(() => {
    if (!droppedKey) return;
    notify.info('Part of the link is not offered to your role', `Left out: ${droppedKey.split(',').join(', ')}.`);
    setSearch((current) => writeAsk(current, JSON.parse(askedKey) as Ask, range, cube), { replace: true });
  }, [droppedKey, askedKey, range, cube, setSearch]);
  const write = (next: Ask) => setSearch((current) => writeAsk(current, next, range, cube), { replace: true });
  const narrow = (filter: string) => {
    if ((asked.filters ?? []).includes(filter)) return;
    write({ ...fromUrl, filters: [...(fromUrl.filters ?? []), filter] });
  };

  const answer = useToolCall<CubeResult>('query_cube', queryArguments(asked, cube, true));
  const grouped = answer.status === 'ready' ? { ...answer, data: inOrder(answer.data, cube) } : answer;
  const totals = useToolCall<CubeResult>('query_cube', queryArguments(asked, cube, false));
  const before = useToolCall<CubeResult>('query_cube', period ? queryArguments({ ...asked, window: period.previous }, cube, false) : null);
  // A tile's course: the engine's figure per period, without the grouping —
  // the grouped answer itself when nothing else groups it.
  const overTime = Boolean(cube.time_dimensions.length && asked.grain !== NONE);
  const separate = overTime && asked.dimension !== NONE;
  const course = useToolCall<CubeResult>('query_cube', separate ? queryArguments({ ...asked, dimension: NONE }, cube, true) : null);
  const courseResult = !overTime ? null : separate ? (course.status === 'ready' ? inOrder(course.data, cube) : null) : grouped.status === 'ready' ? grouped.data : null;
  const members = definition.status === 'ready' ? definition.data : null;
  const describe = (name: string) => members?.measures.find((measure) => measure.name === name);

  return (
    <>
      <Card size="sm">
        <CardContent className="flex flex-col gap-4">
          <form
            className="flex flex-col gap-4 lg:flex-row lg:items-end"
            onSubmit={(event) => {
              event.preventDefault();
              write({ ...draft, filters: fromUrl.filters });
            }}
          >
            <FieldGroup className="flex flex-col gap-4 md:flex-row md:items-end lg:flex-1">
              <Field className="min-w-0 md:flex-1">
                <FieldLabel id="numbers-measures-label">Measures</FieldLabel>
                <ToggleGroup
                  aria-labelledby="numbers-measures-label"
                  multiple
                  variant="outline"
                  size="sm"
                  spacing={1}
                  className="flex-wrap"
                  value={draft.measures}
                  onValueChange={(value) => value.length && setDraft({ ...draft, measures: value as string[] })}
                >
                  {cube.measures.map((measure) => (
                    <ToggleGroupItem key={measure} value={measure} className="font-mono">
                      {measure}
                    </ToggleGroupItem>
                  ))}
                </ToggleGroup>
              </Field>
              {cube.dimensions.length ? (
                <Field className="md:w-40">
                  <FieldLabel htmlFor="numbers-dimension">Group by</FieldLabel>
                  <Select
                    value={draft.dimension}
                    onValueChange={(value) => value && setDraft({ ...draft, dimension: String(value) })}
                    items={[
                      { value: NONE, label: 'Nothing' },
                      ...cube.dimensions.map((name) => ({ value: name, label: name })),
                    ]}
                  >
                    <SelectTrigger id="numbers-dimension" className="w-full" data-testid="numbers-dimension">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={NONE}>Nothing</SelectItem>
                      {cube.dimensions.map((name) => (
                        <SelectItem key={name} value={name}>
                          {name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </Field>
              ) : null}
              {cube.time_dimensions.length ? (
                <Field className="md:w-40">
                  <FieldLabel htmlFor="numbers-grain">Over time</FieldLabel>
                  <Select
                    value={draft.grain}
                    onValueChange={(value) => value && setDraft({ ...draft, grain: String(value) })}
                    items={[
                      { value: NONE, label: 'All time' },
                      ...GRAINS.map((grain) => ({ value: grain, label: `By ${grain}` })),
                    ]}
                  >
                    <SelectTrigger id="numbers-grain" className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={NONE}>All time</SelectItem>
                      {GRAINS.map((grain) => (
                        <SelectItem key={grain} value={grain}>
                          By {grain}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </Field>
              ) : null}
            </FieldGroup>
            <Button type="submit" data-testid="numbers-run">
              <PlayIcon data-icon="inline-start" />
              Ask
            </Button>
          </form>
          <div className="flex flex-wrap items-center gap-2">
            {cube.dimensions.length ? (
              <AddFilter cube={cube} measure={fromUrl.measures[0]!} filters={fromUrl.filters ?? []} onNarrow={narrow} />
            ) : null}
            <FilterChips
              fields={[]}
              values={{}}
              extra={(fromUrl.filters ?? []).map((filter) => {
                const words = filterWords(filter);
                return {
                  key: filter,
                  label: words.dimension,
                  value: words.value,
                  onRemove: () => write({ ...fromUrl, filters: (fromUrl.filters ?? []).filter((entry) => entry !== filter) }),
                };
              })}
              onRemove={() => {}}
              onClear={() => write({ ...fromUrl, filters: [] })}
              testId="numbers-chips"
            />
          </div>
        </CardContent>
      </Card>

      {grouped.status === 'failed' || totals.status === 'failed' ? (
        <ErrorState
          title="The engine refused the question"
          description={grouped.status === 'failed' ? grouped.message : totals.status === 'failed' ? totals.message : ''}
          action={
            <RetryButton
              onRetry={() => {
                grouped.reload();
                totals.reload();
              }}
            />
          }
        />
      ) : (
        <>
          <StatTiles
            testId="numbers-tiles"
            label="Totals of the measures asked"
            tiles={asked.measures.slice(0, 4).map((measure) => {
              const member = describe(measure);
              const values = courseResult ? courseResult.rows.map((row) => Number(row[measure] ?? 0)) : [];
              return {
                key: measure,
                label: measure,
                value: totals.status === 'ready' ? formatMeasure(totals.data.rows[0]?.[measure]) : null,
                note: (
                  <span className="flex flex-col gap-1.5">
                    {period && totals.status === 'ready' && before.status === 'ready' ? (
                      <Comparison current={totals.data.rows[0]?.[measure]} previous={before.data.rows[0]?.[measure]} days={period.days} />
                    ) : null}
                    <span className="line-clamp-2 wrap-anywhere">{member?.description ?? member?.expression ?? ' '}</span>
                    {values.length > 1 ? <Sparkline values={values} testId="numbers-sparkline" /> : null}
                  </span>
                ),
              };
            })}
          />

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            <ChartCard asked={asked} cube={cube} result={grouped.status === 'ready' ? grouped.data : null} onNarrow={narrow} />
            <AboutCard cube={cube} definition={definition.status === 'ready' ? definition.data : null} />
          </div>

          <ResultCard
            asked={asked}
            cube={cube}
            result={grouped.status === 'ready' ? grouped.data : null}
            totals={totals.status === 'ready' ? totals.data : null}
            additive={addsUp(describe(asked.measures[0]!)?.expression)}
            onNarrow={narrow}
          />
        </>
      )}
    </>
  );
}

/**
 * The rows in time order, oldest first, when the result has a time column —
 * the engine was asked for the newest first. Rows of one period keep the
 * order the engine gave them.
 */
export function inOrder(result: CubeResult, cube: CubeSummary): CubeResult {
  const time = timeColumn(result, cube);
  if (!time) return result;
  const at = (row: Record<string, unknown>) => String(row[time] ?? '');
  const rows = result.rows
    .map((row, index) => ({ row, index }))
    .sort((a, b) => (at(a.row) < at(b.row) ? -1 : at(a.row) > at(b.row) ? 1 : a.index - b.index))
    .map(({ row }) => row);
  return { ...result, rows };
}

/** The column `query_cube` names a time dimension's period with. */
function timeColumn(result: CubeResult, cube: CubeSummary): string | undefined {
  const time = cube.time_dimensions[0];
  return time ? result.columns.find((column) => column.startsWith(`${time}__`)) : undefined;
}

/** The id a chart gives a value: a null is never the text "None", and no value is the folded rest. */
const NULL_ID = '\u0000null';
const OTHER_ID = '\u0000other';
function valueId(value: unknown): string {
  return value === null || value === undefined ? NULL_ID : `v:${String(value)}`;
}
function valueLabel(value: unknown): string {
  return value === null || value === undefined ? 'None' : String(value);
}
/** The value a chart id stands for: `undefined` for the folded rest, which is no one value. */
function idValue(id: string): { value: string | null } | undefined {
  if (id === NULL_ID) return { value: null };
  if (id.startsWith('v:')) return { value: id.replace(/^v:/, '') };
  return undefined;
}

/** One series of the chart: its identity, what the legend says, its data key and its colour. */
export interface ChartSeries {
  id: string;
  label: string;
  key: string;
  color: string;
}

/** How many of a dimension's values the colours are worked out over. */
const PALETTE_VALUES = 100;

/**
 * The question asked once for a dimension's colours: its values over the
 * whole cube — no period, no filter — in their own order, so a value is the
 * same colour whichever period or filter is shown.
 */
export function paletteArguments(cube: string, measure: string, dimension: string): Record<string, unknown> {
  return { cube, measures: [measure], dimensions: [dimension], order_by: [`${dimension}:asc`], limit: PALETTE_VALUES };
}

/** A string's own number, the same on every page: where a value falls among the chart colours when it has no place in `order`. */
function hashOf(text: string): number {
  let hash = 0;
  for (const char of text) hash = (hash * 31 + char.codePointAt(0)!) >>> 0;
  return hash;
}

/**
 * The colour a series is drawn in, decided by what it is and never by where
 * it falls in the result shown: a dimension's value takes its place among
 * the cube's values (`order`, from `paletteArguments`), or a place from its
 * own name where that is not known; the folded rest is muted; a measure on
 * its own is the first chart colour.
 */
export function seriesColor(id: string, order: readonly string[] | null): string {
  if (id === OTHER_ID) return 'var(--muted-foreground)';
  if (id.startsWith('measure:')) return chartColor(0);
  const at = order ? order.indexOf(id) : -1;
  return chartColor(at >= 0 ? at : hashOf(id));
}

/** The cube's values of a dimension, as chart ids, in the engine's order: the colours' order. */
export function paletteOrder(result: CubeResult, dimension: string): string[] {
  return [...new Set(result.rows.map((row) => valueId(row[dimension])))];
}

/**
 * The chart's points and series for what was asked. Series and points are
 * told apart by identity, never by their words: a dimension value that is
 * literally "Other" or "None" is its own series, not the folded rest or the
 * nulls, and its figures are not merged into theirs.
 */
export function chartOf(result: CubeResult, cube: CubeSummary, asked: Ask, charted: string, order: readonly string[] | null = null) {
  const time = timeColumn(result, cube);
  const dimension = asked.dimension !== NONE ? asked.dimension : undefined;
  const xKey = time ?? dimension;
  if (!xKey) return null;
  const stacked = Boolean(time && dimension);
  // Series: the dimension's values over time, or the measure itself.
  const totalsBy = new Map<string, { label: string; total: number }>();
  if (stacked) {
    for (const row of result.rows) {
      const id = valueId(row[dimension!]);
      const entry = totalsBy.get(id) ?? { label: valueLabel(row[dimension!]), total: 0 };
      entry.total += Number(row[charted] ?? 0);
      totalsBy.set(id, entry);
    }
  }
  const ranked = [...totalsBy.entries()].sort((a, b) => b[1].total - a[1].total);
  const kept = ranked.slice(0, MAX_SERIES);
  const keptIds = new Set(kept.map(([id]) => id));
  const folded = ranked.length > MAX_SERIES;
  const named = stacked
    ? [...kept.map(([id, entry]) => ({ id, label: entry.label })), ...(folded ? [{ id: OTHER_ID, label: 'Other' }] : [])]
    : [{ id: `measure:${charted}`, label: charted }];
  const series: ChartSeries[] = named.map((entry, index) => ({ ...entry, key: `s${index}`, color: seriesColor(entry.id, order) }));
  const keyOf = new Map(series.map((entry) => [entry.id, entry.key]));
  const points = new Map<string, Record<string, string | number>>();
  for (const row of result.rows) {
    const x = valueId(row[xKey]);
    const point = points.get(x) ?? { x, label: time ? formatPeriod(row[xKey], asked.grain) : valueLabel(row[xKey]) };
    const id = stacked ? (keptIds.has(valueId(row[dimension!])) ? valueId(row[dimension!]) : OTHER_ID) : `measure:${charted}`;
    const key = keyOf.get(id)!;
    point[key] = Number(point[key] ?? 0) + Number(row[charted] ?? 0);
    points.set(x, point);
  }
  const config = Object.fromEntries(
    series.map((entry) => [entry.key, { label: entry.label, color: entry.color }]),
  ) satisfies ChartConfig;
  const sums = series.map((entry) => [...points.values()].reduce((sum, point) => sum + Number(point[entry.key] ?? 0), 0));
  return { data: [...points.values()], series, config, sums, overTime: Boolean(time) };
}

/**
 * The value of the dimension a clicked bar stands for: the series' value
 * when bars are stacked by it, the bar's own when the dimension is the axis;
 * `undefined` for the folded rest, or a chart with no dimension.
 */
export function clickedValue(
  chart: { series: ChartSeries[]; overTime: boolean },
  seriesKey: string,
  point: Record<string, unknown>,
): { value: string | null } | undefined {
  const series = chart.series.find((entry) => entry.key === seriesKey);
  if (!series) return undefined;
  if (chart.overTime) return idValue(series.id);
  return typeof point.x === 'string' ? idValue(point.x) : undefined;
}

function ChartCard({
  asked,
  cube,
  result,
  onNarrow,
}: {
  asked: Ask;
  cube: CubeSummary;
  result: CubeResult | null;
  onNarrow: (filter: string) => void;
}): ReactElement {
  const [charted, setCharted] = useState(asked.measures[0]!);
  const measuresKey = asked.measures.join(',');
  useEffect(() => {
    setCharted((current) => (measuresKey.split(',').includes(current) ? current : measuresKey.split(',')[0]!));
  }, [measuresKey]);

  const dimension = asked.dimension !== NONE ? asked.dimension : undefined;
  // Bars stacked by a dimension's values take their colours from the whole
  // cube's values, asked once; a chart with no such stack asks nothing.
  const stacks = Boolean(dimension && asked.grain !== NONE && cube.time_dimensions.length);
  const palette = useToolCall<CubeResult>('query_cube', stacks ? paletteArguments(cube.name, asked.measures[0]!, dimension!) : null);
  const order = useMemo(
    () => (palette.status === 'ready' && dimension ? paletteOrder(palette.data, dimension) : null),
    [palette, dimension],
  );
  // Drawn once the colours are known (or could not be: then by each value's name), never recoloured under the eye.
  const coloured = !stacks || palette.status === 'ready' || palette.status === 'failed';
  const chart = useMemo(
    () => (result && coloured ? chartOf(result, cube, asked, charted, order) : null),
    [result, coloured, cube, asked, charted, order],
  );
  const measureToggle = (spacing: number) => (
    <ToggleGroup
      aria-label="Measure charted"
      variant="outline"
      size="sm"
      spacing={spacing}
      className="flex-wrap"
      value={[charted]}
      onValueChange={(value) => value[0] && setCharted(value[0] as string)}
    >
      {asked.measures.map((measure) => (
        <ToggleGroupItem key={measure} value={measure} className="font-mono">
          {measure}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
  const by =
    asked.grain !== NONE && cube.time_dimensions.length
      ? `by ${asked.grain}`
      : asked.dimension !== NONE
        ? `by ${asked.dimension}`
        : '';
  const series: BarSeries[] = chart ? chart.series.map((entry) => ({ key: entry.key, label: entry.label, color: entry.color })) : [];

  return (
    <Card className="lg:col-span-2" data-testid="numbers-chart">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2>
            <span className="font-mono">{charted}</span> {by}
          </h2>
        </CardTitle>
        <CardDescription>
          {asked.dimension !== NONE && chart?.overTime ? `Stacked by ${asked.dimension}` : `From ${cube.base_object}`}
        </CardDescription>
        {asked.measures.length > 1 ? <CardAction className="max-sm:hidden">{measureToggle(0)}</CardAction> : null}
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        {/* On a phone the measures do not fit beside the title: they wrap above the chart. */}
        {asked.measures.length > 1 ? <div className="sm:hidden">{measureToggle(1)}</div> : null}
        {!result || !coloured ? (
          <Skeleton className="h-56 w-full" />
        ) : !chart ? (
          <p className="flex h-56 items-center justify-center rounded-lg border border-dashed px-6 text-center text-sm text-muted-foreground">
            Group by a dimension or ask over time to draw a chart.
          </p>
        ) : chart.data.length === 0 ? (
          <p className="flex h-56 items-center justify-center rounded-lg border border-dashed px-6 text-center text-sm text-muted-foreground">
            No rows to count for your role.
          </p>
        ) : (
          <StackedBars
            points={chart.data as BarPoint[]}
            series={series}
            format={(value) => formatMeasure(value)}
            onSelect={
              dimension
                ? (entry, point) => {
                    const picked = clickedValue(chart, entry.key, point);
                    if (picked) onNarrow(valueFilter(dimension, picked.value));
                  }
                : undefined
            }
            selectLabel={dimension ? `Click a bar to count only its ${dimension}.` : undefined}
          />
        )}
        {result?.truncated ? (
          <p className="text-xs text-muted-foreground">More rows exist than the engine returned; the chart shows the first {result.row_count}.</p>
        ) : null}
      </CardContent>
    </Card>
  );
}

function AboutCard({ cube, definition }: { cube: CubeSummary; definition: CubeDefinition | null }): ReactElement {
  const zone = definition?.time_dimensions.find((member) => member.time_zone)?.time_zone;
  const rows: { label: string; value: string }[] = [
    { label: 'Table', value: cube.base_object },
    { label: 'Measures', value: String(cube.measures.length) },
    { label: 'Dimensions', value: String(cube.dimensions.length) },
    { label: 'Over time', value: cube.time_dimensions.join(', ') || 'No' },
    ...(zone ? [{ label: 'Days counted in', value: zone }] : []),
  ];
  return (
    <Card data-testid="numbers-about">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2>About this cube</h2>
        </CardTitle>
        <CardDescription>{definition?.description ?? 'Declared in cubes.yaml beside the metadata.'}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-1 flex-col gap-4">
        <dl className="flex flex-col gap-2.5 text-sm">
          {rows.map((row) => (
            <div key={row.label} className="flex items-center justify-between gap-4">
              <dt className="text-muted-foreground">{row.label}</dt>
              <dd className="min-w-0 truncate font-medium tabular-nums">{row.value}</dd>
            </div>
          ))}
        </dl>
        <Separator />
        <p className="text-xs text-pretty text-muted-foreground">
          {definition?.rows === 'own'
            ? 'Counted over your own rows only: what your role’s select permission lets you see.'
            : 'The same numbers for everyone who holds your role: its select permission bounds no rows to you.'}
        </p>
      </CardContent>
    </Card>
  );
}

/** The question `AddFilter` asks for a dimension's values: its top 20 by the first measure. */
export function topValuesArguments(cube: string, measure: string, dimension: string): Record<string, unknown> {
  return { cube, measures: [measure], dimensions: [dimension], order_by: [`${measure}:desc`], limit: 20 };
}

/**
 * "Add filter": the table block's (table-1) faceted filter as a popover —
 * pick a dimension, then one of its values, the top 20 by the first measure
 * as the engine counts them under the role. Picking one narrows the numbers
 * as a click on a row or a bar does, said by the same chip. The values are
 * asked only while the popover is open.
 */
function AddFilter({
  cube,
  measure,
  filters,
  onNarrow,
}: {
  cube: CubeSummary;
  measure: string;
  filters: string[];
  onNarrow: (filter: string) => void;
}): ReactElement {
  const [open, setOpen] = useState(false);
  const [dimension, setDimension] = useState(cube.dimensions[0]!);
  const values = useToolCall<CubeResult>('query_cube', open ? topValuesArguments(cube.name, measure, dimension) : null);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger render={<Button variant="outline" size="sm" className="border-dashed" data-testid="numbers-add-filter" />}>
        <PlusIcon data-icon="inline-start" />
        Add filter
      </PopoverTrigger>
      <PopoverContent align="start" className="w-72" data-testid="numbers-add-filter-popover">
        <PopoverHeader>
          <PopoverTitle>Count only one value</PopoverTitle>
          <PopoverDescription>The values with the most {measure}, as the engine counts them for your role.</PopoverDescription>
        </PopoverHeader>
        {cube.dimensions.length > 1 ? (
          <Select
            value={dimension}
            onValueChange={(value) => value && setDimension(String(value))}
            items={cube.dimensions.map((name) => ({ value: name, label: name }))}
          >
            <SelectTrigger aria-label="Dimension" className="w-full" data-testid="numbers-filter-dimension">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {cube.dimensions.map((name) => (
                <SelectItem key={name} value={name}>
                  {name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : (
          <span className="text-xs text-muted-foreground">{dimension}</span>
        )}
        {values.status === 'failed' ? (
          <p className="text-xs text-pretty text-destructive">{values.message}</p>
        ) : values.status !== 'ready' ? (
          <div className="flex flex-col gap-1.5" aria-busy="true">
            {Array.from({ length: 4 }, (_, index) => (
              <Skeleton key={index} className="h-7 w-full" />
            ))}
          </div>
        ) : values.data.rows.length === 0 ? (
          <p className="text-xs text-muted-foreground">No {dimension} to count for your role.</p>
        ) : (
          <ul className="-mx-1 flex max-h-64 flex-col overflow-y-auto" aria-label={`Values of ${dimension}`}>
            {values.data.rows.map((row, index) => {
              const filter = valueFilter(dimension, row[dimension]);
              const on = filters.includes(filter);
              const shown = row[dimension] === null || row[dimension] === undefined ? 'None' : String(row[dimension]);
              return (
                <li key={index}>
                  <button
                    type="button"
                    disabled={on}
                    onClick={() => {
                      onNarrow(filter);
                      setOpen(false);
                    }}
                    className="flex w-full items-center justify-between gap-3 rounded-md px-2 py-1.5 text-left text-sm outline-none hover:bg-muted focus-visible:bg-muted disabled:text-muted-foreground"
                    aria-label={`Only ${dimension} ${row[dimension] === null || row[dimension] === undefined ? 'empty' : `= ${shown}`}`}
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      {on ? <CheckIcon className="size-3.5 shrink-0" aria-hidden="true" /> : null}
                      <span className="truncate">{shown}</span>
                    </span>
                    <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatMeasure(row[measure])}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </PopoverContent>
    </Popover>
  );
}

/** A dimension's value in the table, which narrows the numbers to it when clicked. */
function NarrowingValue({ dimension, value, onNarrow }: { dimension: string; value: unknown; onNarrow: (filter: string) => void }): ReactNode {
  const shown = value === null || value === undefined ? '–' : String(value);
  return (
    <button
      type="button"
      onClick={() => onNarrow(valueFilter(dimension, value))}
      aria-label={`Only ${dimension} ${value === null || value === undefined ? 'empty' : `= ${shown}`}`}
      className="group/narrow inline-flex max-w-full min-w-0 items-center gap-1 rounded-sm text-left outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
      data-testid="numbers-narrow"
    >
      <span className="min-w-0 truncate">{shown}</span>
      <ListFilterIcon className="size-3.5 shrink-0 text-muted-foreground opacity-60 group-hover/narrow:opacity-100" aria-hidden="true" />
    </button>
  );
}

function ResultCard({
  asked,
  cube,
  result,
  totals,
  additive,
  onNarrow,
}: {
  asked: Ask;
  cube: CubeSummary;
  result: CubeResult | null;
  totals: CubeResult | null;
  /** The first measure's groups add up to its total (`addsUp`). */
  additive: boolean;
  onNarrow: (filter: string) => void;
}): ReactElement {
  const time = result ? timeColumn(result, cube) : undefined;
  const dimension = asked.dimension !== NONE ? asked.dimension : undefined;
  const keys = [time, dimension].filter((key): key is string => Boolean(key));
  const first = asked.measures[0]!;
  const grand = Number(totals?.rows[0]?.[first] ?? 0);
  const share = additive && dimension && !time && grand > 0;
  const heading = (key: string) => (key === time ? asked.grain.replace(/^./, (c) => c.toUpperCase()) : key);
  const columns: BreakdownColumn<NumberedRow>[] = [
    ...keys.map((key, index) => ({
      key: `key:${key}`,
      header: heading(key),
      className: index === 0 ? 'font-medium' : undefined,
      cell: (row: NumberedRow) =>
        key === time ? (
          formatPeriod(row.values[key], asked.grain)
        ) : (
          <NarrowingValue dimension={key} value={row.values[key]} onNarrow={onNarrow} />
        ),
    })),
    ...asked.measures.map((measure, index) => ({
      key: `measure:${measure}`,
      header: <span className="font-mono">{measure}</span>,
      numeric: true,
      from: index > 1 ? ('md' as const) : undefined,
      className: index === 0 ? 'font-medium' : undefined,
      cell: (row: NumberedRow) => formatMeasure(row.values[measure]),
      total: totals ? formatMeasure(totals.rows[0]?.[measure]) : <Skeleton className="ml-auto h-4 w-12" />,
    })),
    ...(share
      ? [
          {
            key: 'share',
            header: `Share of ${first}`,
            className: 'w-32 sm:w-44',
            cell: (row: NumberedRow) => <ShareBar share={Number(row.values[first] ?? 0) / grand} />,
          },
        ]
      : []),
  ];
  const rows = result ? result.rows.map((values, index) => ({ index, values })) : undefined;

  return (
    <BreakdownTable
      testId="numbers-table"
      title={keys.length ? `By ${keys.map(heading).join(' and ').toLowerCase()}` : 'Result'}
      description={
        result
          ? `${result.row_count} ${result.row_count === 1 ? 'row' : 'rows'}${result.truncated ? ', more exist' : ''}${dimension ? `. Click a ${dimension} to count only it.` : ''}`
          : 'Asking…'
      }
      columns={columns}
      rows={rows}
      rowKey={(row) => String(row.index)}
      // A total row says something only under groups; a lone row is its own total.
      showTotal={keys.length > 0}
      empty="No rows to count for your role."
    />
  );
}

/** A result row with its place in the answer, which is its key: groups need not be unique by value. */
interface NumberedRow {
  index: number;
  values: Record<string, unknown>;
}
