import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** Whether two JSON-shaped values (poll results) hold the same data. */
export function sameJson(a: unknown, b: unknown): boolean {
  return a === b || JSON.stringify(a) === JSON.stringify(b);
}

/** Keep the previous value when a poll returns the same data, so React skips the re-render. */
export function keepIfSame<T>(next: T): <P>(prev: P) => P | T {
  return (prev) => (sameJson(prev, next) ? prev : next);
}
