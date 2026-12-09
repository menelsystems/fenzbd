import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { OverviewPage } from "./OverviewPage";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

describe(OverviewPage, () => {
  it("renders the dashboard from /fenzbd/v1/overview", async () => {
    renderWithProviders(<OverviewPage />);

    await expect(screen.findByText("47.7")).resolves.toBeInTheDocument();
    expect(screen.getByText("Current Job")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL" })).toBeInTheDocument();
    expect(screen.getByText("tv · 2.31 GB · 1,600 articles across 34 files · added 4 min ago")).toBeInTheDocument();
    expect(screen.getByText("74%")).toBeInTheDocument();
    expect(screen.getByText("+3 more")).toBeInTheDocument();
  });

  it("shows the article legend and outlook once the map loads", async () => {
    renderWithProviders(<OverviewPage />);
    const legend = await screen.findByRole("list", { name: "Articles by state" });

    expect(within(legend).getByText("Missing")).toBeInTheDocument();
    expect(within(legend).getByText("Provider B")).toBeInTheDocument();
    expect(screen.getByText("unpack RAR (12 volumes) → tv/Saltmarsh/Season 1/ → notify-plex.sh")).toBeInTheDocument();
  });

  it("inspects the article map from the keyboard", async () => {
    const user = userEvent.setup();
    renderWithProviders(<OverviewPage />);
    const map = await screen.findByRole("slider", { name: "1,600 articles" });
    map.focus();
    await user.keyboard("{End}");

    // Without layout (jsdom) the width is 0, so squares may stand for several articles.
    expect(map.getAttribute("aria-valuetext")).toMatch(/1,600 · waiting$/u);

    await user.keyboard("{Home}");

    expect(map.getAttribute("aria-valuetext")).toMatch(/^#1\b.* · Provider [AB]$/u);
  });

  it("shows a penalised server tersely and retries it", async () => {
    const user = userEvent.setup();
    renderWithProviders(<OverviewPage />);

    await expect(screen.findByText(/^481 too many connections — retry in 6m/u)).resolves.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Retry now" }));
    await waitFor(() => {
      expect(state.calls).toContain("status unblock_server provider-c");
    });
  });

  it("uses no explanatory sentences", async () => {
    const { container } = renderWithProviders(<OverviewPage />);
    await screen.findByText("Current Job");

    // Labels and states only: nothing in the page reads as a sentence.
    expect(container.textContent).not.toMatch(/[a-z]\.\s+[A-Z]/u);
    expect(container.textContent).not.toMatch(/Benched|every article|One job/u);
  });
});
