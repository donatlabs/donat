import { useEffect, useMemo, useState, type ReactElement } from 'react';
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import { BoxIcon, PlayIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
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
import { Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { cn } from '@/lib/utils';
import { AgentEmpty, AgentGate, AgentPage, useToolCall } from './agent';
import { PageHeader } from './page';
import { ErrorState, LoadingState, RetryButton } from './states';

/**
 * The deployment's declared numbers, asked for the way an agent asks: the
 * usage dashboard of the workspace blocks (workspace-2) — a header with the
 * cube chosen where the block chooses its period, one tile per measure, the
 * daily bar chart with its measure toggle and its series legend, the plan
 * card (here: what the cube is and whose rows it counts for this role), and
 * the breakdown table with its share column and total row.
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

/** A measure's value as a tile or a cell prints it. */
export function formatNumber(value: unknown): string {
  if (value === null || value === undefined || value === '') return '–';
  const number = typeof value === 'number' ? value : Number(value);
  if (Number.isNaN(number)) return String(value);
  return number.toLocaleString('en-US', { maximumFractionDigits: 2 });
}

/** A period as the chart's axis and the table's first column say it. */
export function formatPeriod(value: unknown, grain: string): string {
  const at = new Date(`${String(value).replace(/Z?$/, 'Z')}`);
  if (Number.isNaN(at.getTime())) return String(value ?? '');
  const options: Intl.DateTimeFormatOptions =
    grain === 'year'
      ? { year: 'numeric', timeZone: 'UTC' }
      : grain === 'month' || grain === 'quarter'
        ? { month: 'short', year: 'numeric', timeZone: 'UTC' }
        : { month: 'short', day: 'numeric', timeZone: 'UTC' };
  return at.toLocaleDateString('en-US', options);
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

  return (
    <AgentPage testId="agent-numbers">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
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
        <LoadingState />
      ) : !cube ? (
        <AgentEmpty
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
        <Cube key={cube.name} cube={cube} />
      )}
    </AgentPage>
  );
}

function Cube({ cube }: { cube: CubeSummary }): ReactElement {
  const definition = useToolCall<CubeDefinition>('describe_cube', { name: cube.name });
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
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4 lg:gap-4" data-testid="numbers-tiles">
            {asked.measures.slice(0, 4).map((measure) => {
              const member = describe(measure);
              return (
                <Card key={measure} className="gap-1.5">
                  <CardHeader>
                    <CardDescription className="font-mono">{measure}</CardDescription>
                  </CardHeader>
                  <CardContent className="flex flex-col gap-1.5">
                    <span className="font-heading text-xl font-semibold tracking-tight tabular-nums sm:text-2xl">
                      {totals.status === 'ready' ? (
                        formatNumber(totals.data.rows[0]?.[measure])
                      ) : (
                        <Skeleton className="h-7 w-20" />
                      )}
                    </span>
                    <span className="line-clamp-2 text-xs wrap-anywhere text-muted-foreground">
                      {member?.description ?? member?.expression ?? ' '}
                    </span>
                  </CardContent>
                </Card>
              );
            })}
          </div>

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

/** The column `query_cube` names a time dimension's period with. */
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

function timeColumn(result: CubeResult, cube: CubeSummary): string | undefined {
  const time = cube.time_dimensions[0];
  return time ? result.columns.find((column) => column.startsWith(`${time}__`)) : undefined;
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

  const chart = useMemo(() => {
    if (!result) return null;
    const time = timeColumn(result, cube);
    const dimension = asked.dimension !== NONE ? asked.dimension : undefined;
    const xKey = time ?? dimension;
    if (!xKey) return null;
    // Series: the dimension's values over time, or the measure itself.
    const totalsBy = new Map<string, number>();
    if (time && dimension) {
      for (const row of result.rows) {
        const name = String(row[dimension] ?? 'None');
        totalsBy.set(name, (totalsBy.get(name) ?? 0) + Number(row[charted] ?? 0));
      }
    }
    const ranked = [...totalsBy.entries()].sort((a, b) => b[1] - a[1]).map(([name]) => name);
    const kept = ranked.slice(0, MAX_SERIES);
    const folded = ranked.length > MAX_SERIES;
    const seriesNames = time && dimension ? [...kept, ...(folded ? ['Other'] : [])] : [charted];
    const keyOf = (name: string) => `s${seriesNames.indexOf(name)}`;
    const points = new Map<string, Record<string, string | number>>();
    for (const row of result.rows) {
      const x = String(row[xKey] ?? 'None');
      const point = points.get(x) ?? { x, label: time ? formatPeriod(row[xKey], asked.grain) : x };
      const series = time && dimension ? (kept.includes(String(row[dimension] ?? 'None')) ? String(row[dimension] ?? 'None') : 'Other') : charted;
      const key = keyOf(series);
      point[key] = Number(point[key] ?? 0) + Number(row[charted] ?? 0);
      points.set(x, point);
    }
    const config = Object.fromEntries(
      seriesNames.map((name, index) => [`s${index}`, { label: name, color: `var(--chart-${(index % 5) + 1})` }]),
    ) satisfies ChartConfig;
    const sums = seriesNames.map((name) =>
      [...points.values()].reduce((sum, point) => sum + Number(point[keyOf(name)] ?? 0), 0),
    );
    return { data: [...points.values()], seriesNames, config, sums, overTime: Boolean(time) };
  }, [result, cube, asked, charted]);

  const shown = chart ? chart.seriesNames.filter((name) => !hidden.includes(name)) : [];
  const toggle = (name: string) =>
    setHidden((list) =>
      list.includes(name) ? list.filter((entry) => entry !== name) : chart && list.length < chart.seriesNames.length - 1 ? [...list, name] : list,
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
            {chart.seriesNames.length > 1 ? (
              <div role="group" aria-label="Show series" className="flex flex-wrap gap-x-1 gap-y-1">
                {chart.seriesNames.map((name, index) => {
                  const on = !hidden.includes(name);
                  return (
                    <button
                      key={name}
                      type="button"
                      aria-pressed={on}
                      onClick={() => toggle(name)}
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
                      {name}
                      <span className="text-muted-foreground tabular-nums">{formatNumber(chart.sums[index])}</span>
                    </button>
                  );
                })}
              </div>
            ) : null}
            <ChartContainer config={chart.config} className="aspect-auto h-56 w-full" initialDimension={{ width: 560, height: 224 }}>
              <BarChart data={chart.data} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={2}>
                <CartesianGrid vertical={false} />
                <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={16} />
                <YAxis tickLine={false} axisLine={false} width={48} tickCount={4} tickFormatter={(value: number) => formatNumber(value)} />
                <ChartTooltip
                  cursor={{ fill: 'var(--muted)', opacity: 0.6 }}
                  content={<ChartTooltipContent indicator="dot" />}
                />
                {shown.map((name, index) => {
                  const key = `s${chart.seriesNames.indexOf(name)}`;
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
        {definition ? (
          <CardAction>
            <Badge variant="outline">{definition.rows === 'own' ? 'Your rows' : 'Shared'}</Badge>
          </CardAction>
        ) : null}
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

  return (
    <Card>
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2>{keys.length ? `By ${keys.map(heading).join(' and ').toLowerCase()}` : 'Result'}</h2>
        </CardTitle>
        <CardDescription>
          {result ? `${result.row_count} ${result.row_count === 1 ? 'row' : 'rows'}${result.truncated ? ', more exist' : ''}` : 'Asking…'}
        </CardDescription>
      </CardHeader>
      <CardContent className="px-0">
        {!result ? (
          <div className="px-4">
            <Skeleton className="h-24 w-full" />
          </div>
        ) : (
          <Table data-testid="numbers-table">
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                {keys.map((key) => (
                  <TableHead key={key} className="pl-4 text-muted-foreground first:pl-4">
                    {heading(key)}
                  </TableHead>
                ))}
                {asked.measures.map((measure, index) => (
                  <TableHead
                    key={measure}
                    className={cn('text-right font-mono text-muted-foreground', index > 1 && 'hidden md:table-cell', !share && index === asked.measures.length - 1 && 'pr-4')}
                  >
                    {measure}
                  </TableHead>
                ))}
                {share ? <TableHead className="w-32 pr-4 text-muted-foreground sm:w-44">Share of {first}</TableHead> : null}
              </TableRow>
            </TableHeader>
            <TableBody>
              {result.rows.length === 0 ? (
                <TableRow className="hover:bg-transparent">
                  <TableCell colSpan={keys.length + asked.measures.length + (share ? 1 : 0)} className="h-24 text-center text-muted-foreground">
                    No rows to count for your role.
                  </TableCell>
                </TableRow>
              ) : (
                result.rows.map((row, rowIndex) => {
                  const part = share ? Math.round((Number(row[first] ?? 0) / grand) * 100) : 0;
                  return (
                    <TableRow key={rowIndex}>
                      {keys.map((key, index) => (
                        <TableCell key={key} className={cn('pl-4', index === 0 && 'font-medium')}>
                          {key === time ? formatPeriod(row[key], asked.grain) : String(row[key] ?? '–')}
                        </TableCell>
                      ))}
                      {asked.measures.map((measure, index) => (
                        <TableCell
                          key={measure}
                          className={cn('text-right tabular-nums', index === 0 && 'font-medium', index > 1 && 'hidden md:table-cell', !share && index === asked.measures.length - 1 && 'pr-4')}
                        >
                          {formatNumber(row[measure])}
                        </TableCell>
                      ))}
                      {share ? (
                        <TableCell className="pr-4">
                          <span className="flex items-center gap-2">
                            <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                              <span className="block h-full rounded-full bg-primary" style={{ width: `${part}%` }} />
                            </span>
                            <span className="w-9 text-right text-xs text-muted-foreground tabular-nums">{part}%</span>
                          </span>
                        </TableCell>
                      ) : null}
                    </TableRow>
                  );
                })
              )}
            </TableBody>
            {totals && result.rows.length > 0 && keys.length > 0 ? (
              <TableFooter>
                <TableRow className="hover:bg-transparent">
                  <TableCell className="pl-4 font-medium" colSpan={keys.length}>
                    Total
                  </TableCell>
                  {asked.measures.map((measure, index) => (
                    <TableCell
                      key={measure}
                      className={cn('text-right font-medium tabular-nums', index > 1 && 'hidden md:table-cell', !share && index === asked.measures.length - 1 && 'pr-4')}
                    >
                      {formatNumber(totals.rows[0]?.[measure])}
                    </TableCell>
                  ))}
                  {share ? <TableCell className="pr-4" /> : null}
                </TableRow>
              </TableFooter>
            ) : null}
          </Table>
        )}
      </CardContent>
    </Card>
  );
}
