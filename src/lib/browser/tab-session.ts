/** This tab signed in without being remembered. The session lives in the
 *  storage worker alone, so a reload or a new worker ends it. */
let held = false;

export function sessionHeldByTab(): boolean {
  return held;
}

export function setSessionHeldByTab(value: boolean): void {
  held = value;
}
