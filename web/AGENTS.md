# web/ — agent instructions

The dashboard: TanStack Start (SPA mode), React 19, Tailwind v4, TanStack Query/Router.
`pnpm -C web check` must pass before every commit (oxlint `--deny-warnings`, tsc, Vitest,
react-doctor at 100, prettier, build).

## Components: Base UI only

[Base UI](https://base-ui.com/) (`@base-ui/react`) is the component library. Don't add
another one (Radix, shadcn, Headless UI, MUI, React Aria, …) and don't hand-roll a widget
Base UI already has.

- Every interactive control is a Base UI part: Button, Input/Field, Select, Checkbox, Tabs,
  Toggle/ToggleGroup, Toolbar, Menu, Dialog, Tooltip, Toast, Progress, and so on. No raw
  `<button>`, `<select>`, `<input type="checkbox|radio">`, `<dialog>`, `popover`, or
  `title=` tooltips.
- Use the wrappers in `src/components/ui/` (`Button`, `TextField`, `SelectField`,
  `CheckField`, `Checkbox`, `Dialog`, `ConfirmDialog`, `Menu`, `Tooltip`, `ProgressBar`,
  `Toaster` + `toast()`), so styling stays in one place. Need something new? Add a wrapper
  there, built on the Base UI part, then use it.
- Wrappers take explicit props. react-doctor and oxlint forbid prop spreading and `style` on
  components.
- Style with Tailwind on `className`, using Base UI's state attributes (`data-checked`,
  `data-highlighted`, `data-active`, `data-pressed`, …), not JS state classes.
- Popups portal to `<body>`. The app root is `isolate` (see `RootDocument.tsx`), so don't add
  z-index wars.
- Base UI's docs ship in the package: `node_modules/@base-ui/react/docs/react/components/*.md`.
  Read the relevant one before using a part.

Allowed exceptions, because Base UI has no equivalent: the NZB file picker
(`<input type="file">` in `AddNzbDialog`), and the visually hidden range input that gives
keyboard access to the article-map canvas (`ArticleCanvas`).

## Copy

Terse labels and data only. No filler sentences, no marketing tone.

## Tests

- `renderWithProviders` renders under StrictMode inside a memory router. Rendering is
  async, so query with `findBy*` first.
- Base UI popups open asynchronously too: `await screen.findByRole("menu")`, and so on.
- Assert on roles and names (`menuitemradio`, `tab`, `checkbox`), not on markup.
