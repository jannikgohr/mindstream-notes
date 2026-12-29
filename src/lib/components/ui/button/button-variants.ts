import { tv, type VariantProps } from 'tailwind-variants';
import type { WithElementRef } from 'bits-ui';
import type {
  HTMLAnchorAttributes,
  HTMLButtonAttributes
} from 'svelte/elements';

/**
 * Variants and types for the Button component live in a plain .ts file
 * (not the component's <script module>) because TypeScript's ambient
 * `declare module '*.svelte'` shim only exposes a default export. Putting
 * named exports on a `.svelte` import works under svelte-check / IDE,
 * but plain `tsc` falls back to the shim and complains
 * (TS2614 "has no exported member"). Keeping them here is the same
 * pattern shadcn-svelte uses upstream.
 */

export const buttonVariants = tv({
  base: 'inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium ring-offset-background transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:size-4 [&_svg]:shrink-0',
  variants: {
    variant: {
      default: 'bg-primary text-primary-foreground hover:bg-primary/90',
      destructive:
        'bg-destructive text-destructive-foreground hover:bg-destructive/90',
      outline:
        'border border-input bg-background hover:bg-accent hover:text-accent-foreground',
      secondary: 'bg-secondary text-secondary-foreground hover:bg-secondary/80',
      // No ring offset: the offset band is painted in --background, which is
      // not the surface a ghost button sits on (the top bar, sidebars), so it
      // showed as a stray frame between the hover fill and the ring.
      ghost:
        'hover:bg-accent hover:text-accent-foreground focus-visible:ring-offset-0',
      link: 'text-primary underline-offset-4 hover:underline'
    },
    size: {
      default: 'h-9 px-4 py-2',
      sm: 'h-8 rounded-md px-3 text-xs',
      lg: 'h-10 rounded-md px-8',
      icon: 'h-8 w-8'
    }
  },
  defaultVariants: {
    variant: 'default',
    size: 'default'
  }
});

export type ButtonVariant = VariantProps<typeof buttonVariants>['variant'];
export type ButtonSize = VariantProps<typeof buttonVariants>['size'];

export type ButtonProps = WithElementRef<HTMLButtonAttributes> &
  WithElementRef<HTMLAnchorAttributes> & {
    variant?: ButtonVariant;
    size?: ButtonSize;
    /** Whether what the button started is still running. Draws a spinner
     *  over the label, so the button keeps its width. Does not disable it. */
    busy?: boolean;
    /** The button's name for assistive technology while it is busy. */
    busyLabel?: string;
  };
