import { act, renderHook, waitFor } from "@testing-library/react";
import { ReactNode } from "react";

const mockGetPrefs = jest.fn();
const mockPutPrefs = jest.fn();
jest.mock("@/lib/indexer", () => ({
  getWalletPreferences: (...a: unknown[]) => mockGetPrefs(...a),
  putWalletPreferences: (...a: unknown[]) => mockPutPrefs(...a),
}));

import {
  SETTINGS_KEY,
  SettingsProvider,
  defaultSettings,
  useSettings,
} from "@/context/SettingsContext";

const wrapper =
  (publicKey: string | null) =>
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <SettingsProvider publicKey={publicKey}>{children}</SettingsProvider>
    );
  };

describe("SettingsProvider (#1365)", () => {
  beforeEach(() => {
    localStorage.clear();
    mockGetPrefs.mockReset().mockResolvedValue({});
    mockPutPrefs.mockReset().mockResolvedValue({});
  });

  it("saves the full preference payload to the indexer", async () => {
    const { result } = renderHook(() => useSettings(), { wrapper: wrapper("GWALLET") });
    await waitFor(() => expect(result.current.prefsLoaded).toBe(true));

    await act(async () => {
      await result.current.saveSettings({
        ...result.current.settings,
        offerUpdates: false,
        auctionEndings: false,
        language: "fr",
      });
    });

    expect(mockPutPrefs).toHaveBeenCalledWith("GWALLET", {
      theme: defaultSettings.theme,
      currency: defaultSettings.currency,
      priceAlerts: defaultSettings.priceAlerts,
      offerUpdates: false,
      auctionEndings: false,
      language: "fr",
    });
  });

  it("writes one storage key that keeps notification choices after a save", async () => {
    const { result } = renderHook(() => useSettings(), { wrapper: wrapper(null) });

    await act(async () => {
      await result.current.saveSettings({ ...result.current.settings, offerUpdates: false });
    });
    await act(async () => {
      await result.current.saveSettings({ ...result.current.settings, theme: "light" });
    });

    const stored = JSON.parse(localStorage.getItem(SETTINGS_KEY)!);
    expect(stored.offerUpdates).toBe(false);
    expect(stored.theme).toBe("light");
    expect(mockPutPrefs).not.toHaveBeenCalled(); // no wallet connected
  });

  it("applies indexer preferences, including notification fields and language", async () => {
    mockGetPrefs.mockResolvedValue({ offerUpdates: false, auctionEndings: false, language: "sw" });
    const { result } = renderHook(() => useSettings(), { wrapper: wrapper("GWALLET") });

    await waitFor(() => expect(result.current.prefsLoaded).toBe(true));

    expect(result.current.settings).toMatchObject({
      offerUpdates: false,
      auctionEndings: false,
      language: "sw",
    });
  });
});
