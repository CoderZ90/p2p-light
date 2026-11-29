import type { ComponentProps } from "react"

// Adapted from the shadcn/ui New York table for the discovery ledger.
export function Table(props: ComponentProps<"table">) {
  return <div data-slot="table-container" className="relative w-full overflow-x-auto">
    <table data-slot="table" className="w-full caption-bottom text-sm" {...props} />
  </div>
}
