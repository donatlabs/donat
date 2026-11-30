import { useEffect, useState, type ReactElement } from 'react';
import { Area, AreaChart, Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import { type ChartConfig, ChartContainer, ChartTooltip, ChartTooltipContent } from '@/components/ui/chart';
import { cn } from '@/lib/utils';
import { formatNumber } from './format';

/**
 * Figures over time, stacked by what they are made of: the daily bar chart
 * of the dashboard workspace block (workspace-2) — a series legend whose
 * entries hide and show their bars, and the bars stacked on one another —
 * drawn the one way for Numbers, Calls' Totals and Unanswered.
 *
 * Colours are the design system's chart tokens (`var(--chart-n)`) or another
 * token a series names (`var(--destructive)` for a failure); never a colour
 * value of its own.
 */

/** One stack of the bars: its data key in the points, what the legend says, its colour token. */
export interface BarSeries {
  key: string;
  label: string;
  /** A token: `var(--chart-1)`, `var(--destructive)`. */
  color: string;
}

/** One bar: what the axis says under it (`label`), and a figure per series key. */
export type BarPoint = { label: string } & Record<string, string | number>;

/** The n-th chart token, cycling through the five the system has. */
export function chartColor(index: number): string {
  return `var(--chart-${(index % 5) + 1})`;
}

/** Each series' sum over the points, in the series' order: the legend's figures. */
export function seriesSums(points: BarPoint[], series: BarSeries[]): number[] {
  return series.map((entry) => points.reduce((sum, point) => sum + Number(point[entry.key] ?? 0), 0));
}

export function StackedBars({
  points,
  series,
  format = (value: number) => formatNumber(value),
  onSelect,
  selectLabel,
  className,
  testId,
}: {
  points: BarPoint[];
  series: BarSeries[];
  /** How a figure is printed on the axis and in the legend. */
  format?: (value: number) => string;
  /**
   * A bar's segment was clicked: the series it belongs to and the point. A
   * screen narrows what it shows to it (a drill-down).
   */
  onSelect?: (series: BarSeries, point: BarPoint) => void;
  /** What clicking a segment does, for the chart's description. */
  selectLabel?: string;
  className?: string;
  testId?: string;
}): ReactElement {
  const [hidden, setHidden] = useState<string[]>([]);
  const identity = series.map((entry) => `${entry.key}=${entry.label}`).join('\n');
  // A new set of series is a new chart: nothing of the last one stays hidden.
  useEffect(() => setHidden([]), [identity]);
  const shown = series.filter((entry) => !hidden.includes(entry.key));
  const sums = seriesSums(points, series);
  const toggle = (key: string) =>
    setHidden((list) =>
      list.includes(key) ? list.filter((entry) => entry !== key) : list.length < series.length - 1 ? [...list, key] : list,
    );
  const config = Object.fromEntries(series.map((entry) => [entry.key, { label: entry.label, color: entry.color }])) satisfies ChartConfig;

  return (
    <div className={cn('flex flex-col gap-4', className)} data-testid={testId}>
      {series.length > 1 ? (
        <div role="group" aria-label="Show series" className="flex flex-wrap gap-x-1 gap-y-1">
          {series.map((entry, index) => {
            const on = !hidden.includes(entry.key);
            return (
              <button
                key={entry.key}
                type="button"
                aria-pressed={on}
                onClick={() => toggle(entry.key)}
                className={cn(
                  'flex items-center gap-2 rounded-md px-2 py-1 text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring',
                  !on && 'text-muted-foreground line-through',
                )}
              >
                <span
                  aria-hidden="true"
                  className="size-2.5 rounded-[3px] ring-1 ring-foreground/10"
                  style={{ backgroundColor: on ? entry.color : 'transparent' }}
                />
                {entry.label}
                <span className="text-muted-foreground tabular-nums">{format(sums[index] ?? 0)}</span>
              </button>
            );
          })}
        </div>
      ) : null}
      <ChartContainer
        config={config}
        className={cn('aspect-auto h-56 w-full', onSelect && '[&_.recharts-bar-rectangle]:cursor-pointer')}
        initialDimension={{ width: 560, height: 224 }}
        aria-description={onSelect ? selectLabel : undefined}
      >
        <BarChart data={points} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={2}>
          <CartesianGrid vertical={false} />
          <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={16} />
          <YAxis tickLine={false} axisLine={false} width={48} tickCount={4} tickFormatter={(value: number) => format(value)} />
          <ChartTooltip cursor={{ fill: 'var(--muted)', opacity: 0.6 }} content={<ChartTooltipContent indicator="dot" />} />
          {shown.map((entry, index) => (
            <Bar
              key={entry.key}
              dataKey={entry.key}
              stackId="stack"
              fill={`var(--color-${entry.key})`}
              stroke="var(--card)"
              strokeWidth={1.5}
              radius={index === shown.length - 1 ? [4, 4, 0, 0] : 0}
              isAnimationActive={false}
              onClick={onSelect ? (data: { payload?: BarPoint }) => data.payload && onSelect(entry, data.payload) : undefined}
            />
          ))}
        </BarChart>
      </ChartContainer>
    </div>
  );
}

/**
 * A figure's course over a window, small, under the figure in a tile: the KPI
 * card's sparkline (card-10) — an area in the primary colour, no axes, hidden
 * from assistive technology (the tile's figure and note say it in words).
 */
export function Sparkline({ values, testId }: { values: number[]; testId?: string }): ReactElement | null {
  if (values.length < 2) return null;
  const data = values.map((value, index) => ({ index, value }));
  return (
    <ChartContainer
      config={{ value: { label: 'Value', color: 'var(--primary)' } }}
      className="aspect-auto h-10 w-full"
      initialDimension={{ width: 240, height: 40 }}
      aria-hidden="true"
      data-testid={testId}
    >
      <AreaChart data={data} margin={{ top: 4, right: 0, bottom: 2, left: 0 }}>
        <YAxis hide domain={['dataMin', 'dataMax']} />
        <Area
          dataKey="value"
          type="monotone"
          stroke="var(--color-value)"
          strokeWidth={2}
          fill="var(--color-value)"
          fillOpacity={0.08}
          isAnimationActive={false}
          dot={false}
        />
      </AreaChart>
    </ChartContainer>
  );
}

/**
 * Every UTC day from `from` up to `to` (exclusive), as `YYYY-MM-DD` — the days
 * an engine that counts per UTC day (`call_totals`, `unanswered_totals`)
 * names — so a day with nothing is a bar of nothing, not a missing bar.
 * At most `max` days; `[]` for an open window (nothing to fill between).
 */
export function utcDays(from: string | undefined, to: string, max = 400): string[] {
  if (!from) return [];
  const day = 86_400_000;
  const start = Math.floor(new Date(from).getTime() / day) * day;
  const end = new Date(to).getTime();
  if (Number.isNaN(start) || Number.isNaN(end)) return [];
  const days: string[] = [];
  for (let at = start; at < end && days.length < max; at += day) days.push(new Date(at).toISOString().split('T')[0]!);
  return days;
}
