import { toast } from '@/components/ui/toast';

/**
 * Every transient message the panel shows, through the design system's toast
 * manager (`<Toaster />` is mounted once, in `components/providers.tsx`).
 *
 * Errors are worded for the person reading them: an engine refusal arrives as
 * the engine's own sentence, and a failed request without one says what
 * happened instead of printing a stack.
 */
export const notify = {
  success(title: string, description?: string): void {
    toast.add({ title, description, type: 'success' });
  },
  info(title: string, description?: string): void {
    toast.add({ title, description, type: 'info' });
  },
  error(title: string, description?: string): void {
    toast.add({ title, description, type: 'error' });
  },
};

/** The sentence to show for a failure, never `[object Object]`. */
export function failureMessage(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message;
  if (typeof error === 'string' && error) return error;
  return fallback;
}
