import { cn } from "cn"
import { Loader2Icon } from "lucide-react"

// citrus · registry v1 · shadcn-ui/ui@4233ed1c

function Spinner({ className, ...props }: React.ComponentProps<typeof Loader2Icon>) {
  return (
    <Loader2Icon data-slot="spinner" role="status" aria-label="Loading" className={cn("size-4 animate-spin", className)} {...props} />
  )
}

export { Spinner }
