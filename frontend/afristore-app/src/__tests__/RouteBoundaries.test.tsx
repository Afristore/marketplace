import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import RouteError from "../app/error";
import RouteLoading from "../app/loading";
import NotFound from "../app/not-found";

describe("route-level boundaries (#1354)", () => {
  it("announces the error and lets the user retry", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const reset = vi.fn();
    render(<RouteError error={Object.assign(new Error("boom"), { digest: "abc" })} reset={reset} />);

    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.getByText("Error ID: abc")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(reset).toHaveBeenCalledTimes(1);
  });

  it("exposes a loading status", () => {
    render(<RouteLoading />);
    expect(screen.getByRole("status")).toBeTruthy();
  });

  it("links back home from the not-found page", () => {
    render(<NotFound />);
    expect(screen.getByRole("link", { name: "Back to Home" }).getAttribute("href")).toBe("/");
  });
});
