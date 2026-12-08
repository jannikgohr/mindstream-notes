// The storage check `pnpm test:sqlite` drives. The Pages demo leaves it out.
export const prerender = import.meta.env.VITE_BROWSER_DEMO !== '1';
