import { useEffect, useMemo, useState, type ReactElement } from 'react';
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import { BoxIcon, PlayIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { type ChartConfig, ChartContainer, ChartTooltip, ChartTooltipContent } from '@/components/ui/chart';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { cn } from '@/lib/utils';
import { AgentGate, ScopeBadge, ScreenSkeleton, StatTiles, useToolCall, type ToolCall } from './agent';
import { formatNumber as formatFigure } from './format';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { BreakdownTable, ShareBar, type BreakdownColumn } from './table';

/**
 * The deployment's declared numbers, asked for the way an agent asks: the
 * usage dashboard of the workspace blocks (workspace-2) — a header with the
 * cube chosen where the block chooses its period, one tile per measure, the
 * daily bar chart with its measure toggle and its series legend, the plan
 * card (here: what the cube is), and the breakdown card table with its share
 * column and total row. Whose rows the cube counts for this role is the
 * section-header block's badge (section-header-3) beside the title, in the
 * words Calls and Unanswered use.
 *
 * Every number comes from `query_cube`, planned by the engine into one
 * statement under the caller's row filter. The panel adds nothing up: the
 * tiles and the table's total row are a second `query_cube` of the same
 * measures without the grouping, so an average or a distinct count is the
 * engine's, not a sum of the rows above it.
 */

const TITLE = 'Numbers';
const DESCRIPTION =
  'The numbers this deployment declares, computed by the engine under your role. Times are in each cube’s own zone.';

const GRAINS = ['day', 'week', 'month', 'quarter', 'year'] as const;
const NONE = '__none__';
/** The series a chart draws before the rest are folded into one. */
const MAX_SERIES = 5;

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

interface Ask {
  cube: string;
  measures: string[];
  dimension: string;
  grain: string;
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

/** The arguments of `query_cube` for what was asked: grouped, or the grand total. */
export function queryArguments(ask: Ask, cube: CubeSummary, grouped: boolean): Record<string, unknown> {
  const args: Record<string, unknown> = { cube: ask.cube, measures: ask.measures };
  if (!grouped) return args;
  if (ask.dimension !== NONE) args.dimensions = [ask.dimension];
  const time = cube.time_dimensions[0];
  if (time && ask.grain !== NONE) {
    args.time_dimension = `${time}:${ask.grain}`;
    // The newest periods first, so a cube with more groups than the engine
    // returns shows the latest of them rather than the oldest; `inOrder`
    // puts them back in time order for the chart and the table.
    args.order_by = [`${time}:desc`];
  } else if (ask.dimension !== NONE) {
    // A genuine top-N: the biggest groups first.
    args.order_by = [`${ask.measures[0]}:desc`];
  }
  return args;
}

export function NumbersScreen(): ReactElement {
  return (
    <AgentGate screen="numbers" title={TITLE} description={DESCRIPTION} testId="agent-numbers">
      {() => <Numbers />}
    </AgentGate>
  );
}

function Numbers(): ReactElement {
  const cubes = useToolCall<{ cubes: CubeSummary[] }>('list_cubes', {});
  const [chosen, setChosen] = useState<string | null>(null);
  const list = cubes.status === 'ready' ? cubes.data.cubes : [];
  const cube = list.find((entry) => entry.name === chosen) ?? list[0];
  // Asked here, not in the cube's body: whose rows it counts is the header's badge.
  const definition = useToolCall<CubeDefinition>('describe_cube', cube ? { name: cube.name } : null);
  const described = definition.status === 'ready' && definition.data.name === cube?.name ? definition.data : null;

  return (
    <Page testId="agent-numbers">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        badge={described ? <ScopeBadge rows={described.rows} testId="numbers-whose" /> : null}
        actions={
          list.length > 0 && cube ? (
            <Select
              value={cube.name}
              onValueChange={(value) => value && setChosen(String(value))}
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
          ) : null
        }
      />
      {cubes.status === 'failed' ? (
        <ErrorState
          title="The cubes could not be listed"
          description={cubes.message}
          action={<RetryButton onRetry={cubes.reload} />}
        />
      ) : cubes.status !== 'ready' ? (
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

function Cube({ cube, definition }: { cube: CubeSummary; definition: ToolCall<CubeDefinition> }): ReactElement {
  const initial: Ask = {
    cube: cube.name,
    // As many as the row of tiles holds.
    measures: cube.measures.slice(0, 4),
    dimension: cube.dimensions[0] ?? NONE,
    grain: cube.time_dimensions.length ? 'day' : NONE,
  };
  const [draft, setDraft] = useState<Ask>(initial);
  const [asked, setAsked] = useState<Ask>(initial);
  const answer = useToolCall<CubeResult>('query_cube', queryArguments(asked, cube, true));
  const grouped = answer.status === 'ready' ? { ...answer, data: inOrder(answer.data, cube) } : answer;
  const totals = useToolCall<CubeResult>('query_cube', queryArguments(asked, cube, false));
  const members = definition.status === 'ready' ? definition.data : null;
  const describe = (name: string) => members?.measures.find((measure) => measure.name === name);

  return (
    <>
      <Card size="sm">
        <CardContent>
          <form
            className="flex flex-col gap-4 lg:flex-row lg:items-end"
            onSubmit={(event) => {
              event.preventDefault();
              setAsked(draft);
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
                    <SelectTrigger id="numbers-dimension" className="w-full">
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
              return {
                key: measure,
                label: measure,
                value: totals.status === 'ready' ? formatMeasure(totals.data.rows[0]?.[measure]) : null,
                note: <span className="line-clamp-2 wrap-anywhere">{member?.description ?? member?.expression ?? ' '}</span>,
              };
            })}
          />

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            <ChartCard asked={asked} cube={cube} result={grouped.status === 'ready' ? grouped.data : null} />
            <AboutCard cube={cube} definition={definition.status === 'ready' ? definition.data : null} />
          </div>

          <ResultCard
            asked={asked}
            cube={cube}
            result={grouped.status === 'ready' ? grouped.data : null}
            totals={totals.status === 'ready' ? totals.data : null}
            additive={addsUp(describe(asked.measures[0]!)?.expression)}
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

/** One series of the chart: its identity, what the legend says, and its data key. */
export interface ChartSeries {
  id: string;
  label: string;
  key: string;
}

/**
 * The chart's points and series for what was asked. Series and points are
 * told apart by identity, never by their words: a dimension value that is
 * literally "Other" or "None" is its own series, not the folded rest or the
 * nulls, and its figures are not merged into theirs.
 */
export function chartOf(result: CubeResult, cube: CubeSummary, asked: Ask, charted: string) {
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
  const series: ChartSeries[] = named.map((entry, index) => ({ ...entry, key: `s${index}` }));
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
    series.map((entry, index) => [entry.key, { label: entry.label, color: `var(--chart-${(index % 5) + 1})` }]),
  ) satisfies ChartConfig;
  const sums = series.map((entry) => [...points.values()].reduce((sum, point) => sum + Number(point[entry.key] ?? 0), 0));
  return { data: [...points.values()], series, config, sums, overTime: Boolean(time) };
}

function ChartCard({
  asked,
  cube,
  result,
}: {
  asked: Ask;
  cube: CubeSummary;
  result: CubeResult | null;
}): ReactElement {
  const [charted, setCharted] = useState(asked.measures[0]!);
  const [hidden, setHidden] = useState<string[]>([]);
  useEffect(() => {
    setCharted((current) => (asked.measures.includes(current) ? current : asked.measures[0]!));
    setHidden([]);
  }, [asked]);

  const chart = useMemo(() => (result ? chartOf(result, cube, asked, charted) : null), [result, cube, asked, charted]);

  const shown = chart ? chart.series.filter((entry) => !hidden.includes(entry.id)) : [];
  const toggle = (id: string) =>
    setHidden((list) =>
      list.includes(id) ? list.filter((entry) => entry !== id) : chart && list.length < chart.series.length - 1 ? [...list, id] : list,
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
        {!result ? (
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
          <>
            {chart.series.length > 1 ? (
              <div role="group" aria-label="Show series" className="flex flex-wrap gap-x-1 gap-y-1">
                {chart.series.map((entry, index) => {
                  const on = !hidden.includes(entry.id);
                  return (
                    <button
                      key={entry.id}
                      type="button"
                      aria-pressed={on}
                      onClick={() => toggle(entry.id)}
                      className={cn(
                        'flex items-center gap-2 rounded-md px-2 py-1 text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring',
                        !on && 'text-muted-foreground line-through',
                      )}
                    >
                      <span
                        aria-hidden="true"
                        className="size-2.5 rounded-[3px] ring-1 ring-foreground/10"
                        style={{ backgroundColor: on ? `var(--chart-${(index % 5) + 1})` : 'transparent' }}
                      />
                      {entry.label}
                      <span className="text-muted-foreground tabular-nums">{formatMeasure(chart.sums[index])}</span>
                    </button>
                  );
                })}
              </div>
            ) : null}
            <ChartContainer config={chart.config} className="aspect-auto h-56 w-full" initialDimension={{ width: 560, height: 224 }}>
              <BarChart data={chart.data} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={2}>
                <CartesianGrid vertical={false} />
                <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={16} />
                <YAxis tickLine={false} axisLine={false} width={48} tickCount={4} tickFormatter={(value: number) => formatMeasure(value)} />
                <ChartTooltip
                  cursor={{ fill: 'var(--muted)', opacity: 0.6 }}
                  content={<ChartTooltipContent indicator="dot" />}
                />
                {shown.map((entry, index) => {
                  const key = entry.key;
                  return (
                    <Bar
                      key={key}
                      dataKey={key}
                      stackId="numbers"
                      fill={`var(--color-${key})`}
                      stroke="var(--card)"
                      strokeWidth={1.5}
                      radius={index === shown.length - 1 ? [4, 4, 0, 0] : 0}
                      isAnimationActive={false}
                    />
                  );
                })}
              </BarChart>
            </ChartContainer>
          </>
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

function ResultCard({
  asked,
  cube,
  result,
  totals,
  additive,
}: {
  asked: Ask;
  cube: CubeSummary;
  result: CubeResult | null;
  totals: CubeResult | null;
  /** The first measure's groups add up to its total (`addsUp`). */
  additive: boolean;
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
      cell: (row: NumberedRow) => (key === time ? formatPeriod(row.values[key], asked.grain) : String(row.values[key] ?? '–')),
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
        result ? `${result.row_count} ${result.row_count === 1 ? 'row' : 'rows'}${result.truncated ? ', more exist' : ''}` : 'Asking…'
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
