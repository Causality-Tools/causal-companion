// The tests' window is as wide as the app's opens (1280 px), not jsdom's 1024: under 1,200 px the project pane
// folds itself (S270), and a test of that sets its own width.
Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 1280 });
