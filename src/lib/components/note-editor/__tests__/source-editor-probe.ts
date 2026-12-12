/** What the source editor stand-in shows, and a way to type into it. */
export const sourceProbe = {
  text: '',
  type: (_value: string): void => {
    throw new Error('the source editor is not mounted');
  }
};
