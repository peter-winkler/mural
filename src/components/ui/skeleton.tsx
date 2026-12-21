import { cn } from "@/lib/utils";

/** A static placeholder; add `animate-pulse` only while something is actually loading. */
function Skeleton({
  className,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn("rounded-md bg-surface-hover", className)}
      {...props}
    />
  );
}

export { Skeleton };
