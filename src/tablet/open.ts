// How the chat asks the app to show a file. Workspace sets `file` while it is on
// screen (`from` is the session the path was tapped in, so Back can return to it): it brings up the Files tab (a phone) and opens the file there.
export const opener: { file: (path: string, line?: number, from?: string) => Promise<void> } = {
  file: async () => {
    throw new Error("No folder is open");
  },
};
