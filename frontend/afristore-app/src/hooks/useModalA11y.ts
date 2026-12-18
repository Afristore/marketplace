import { useEffect } from "react";
import { useFocusTrap } from "./useFocusTrap";

/**
 * Shared dialog behaviour: focus trap (via useFocusTrap), Escape-to-close,
 * focus restoration to the trigger, and body scroll lock while open.
 *
 * `canClose` lets a modal block Escape while an action is pending.
 */
export function useModalA11y(
  isOpen: boolean,
  onClose: () => void,
  canClose = true,
) {
  const ref = useFocusTrap(isOpen);

  useEffect(() => {
    if (!isOpen) return;
    const trigger = document.activeElement as HTMLElement | null;
    const prevOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => {
      document.body.style.overflow = prevOverflow;
      trigger?.focus?.();
    };
  }, [isOpen]);

  useEffect(() => {
    if (!isOpen || !canClose) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [isOpen, canClose, onClose]);

  return ref;
}
