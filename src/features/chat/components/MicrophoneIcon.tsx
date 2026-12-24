import { forwardRef, type ComponentPropsWithoutRef } from "react";

/**
 * Local mic glyph — `@radix-ui/react-icons` has no microphone icon
 * (https://github.com/radix-ui/icons/issues/167). Matches Radix 15×15 style.
 */
export const MicrophoneIcon = forwardRef<
  SVGSVGElement,
  ComponentPropsWithoutRef<"svg"> & { color?: string }
>(function MicrophoneIcon({ color = "currentColor", ...props }, forwardedRef) {
  return (
    <svg
      width="15"
      height="15"
      viewBox="0 0 15 15"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      {...props}
      ref={forwardedRef}
    >
      <path
        d="M7.5 1.05C6.25736 1.05 5.25 2.05736 5.25 3.3V7.2C5.25 8.44264 6.25736 9.45 7.5 9.45C8.74264 9.45 9.75 8.44264 9.75 7.2V3.3C9.75 2.05736 8.74264 1.05 7.5 1.05ZM4.25 3.3C4.25 1.50508 5.70508 0.05 7.5 0.05C9.29492 0.05 10.75 1.50508 10.75 3.3V7.2C10.75 8.99492 9.29492 10.45 7.5 10.45C5.70508 10.45 4.25 8.99492 4.25 7.2V3.3ZM2.5 6.75C2.5 6.47386 2.72386 6.25 3 6.25C3.27614 6.25 3.5 6.47386 3.5 6.75V7.2C3.5 9.40914 5.29086 11.2 7.5 11.2C9.70914 11.2 11.5 9.40914 11.5 7.2V6.75C11.5 6.47386 11.7239 6.25 12 6.25C12.2761 6.25 12.5 6.47386 12.5 6.75V7.2C12.5 9.78736 10.5601 11.9231 8.05 12.2295V13.5H9.75C10.0261 13.5 10.25 13.7239 10.25 14C10.25 14.2761 10.0261 14.5 9.75 14.5H5.25C4.97386 14.5 4.75 14.2761 4.75 14C4.75 13.7239 4.97386 13.5 5.25 13.5H6.95V12.2295C4.43987 11.9231 2.5 9.78736 2.5 7.2V6.75Z"
        fill={color}
        fillRule="evenodd"
        clipRule="evenodd"
      />
    </svg>
  );
});
