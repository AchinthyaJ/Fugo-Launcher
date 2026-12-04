/**
 * The launcher's background. `src` picks the image; `mode` adjusts the toning scrim:
 * - `"home"`: toned down at the top, gradually decreasing toward the bottom.
 * - `"pages"`: toned down at the top and corners, with only a very light tint in the center.
 */
export default function ArtworkBackground({
  src = "/assets/backgrounds/1.png",
  mode = "pages",
}: {
  src?: string;
  mode?: "home" | "pages";
}) {
  return (
    <div aria-hidden="true" className="absolute inset-0 z-0 overflow-hidden pointer-events-none bg-[#07090F]">
      <img
        src={src}
        alt=""
        draggable={false}
        className="w-full h-full object-cover object-center scale-105 brightness-[0.74] saturate-[1.06] transition-all duration-300"
      />
      {mode === "home" ? (
        <div className="absolute inset-0 bg-gradient-to-b from-[#07090F]/85 via-[#07090F]/35 to-transparent" />
      ) : (
        <>
          <div className="absolute inset-0 bg-gradient-to-b from-[#07090F]/80 via-[#07090F]/10 to-transparent" />
          <div className="absolute inset-0 bg-[radial-gradient(ellipse_at_center,rgba(7,9,15,0.12)_0%,rgba(7,9,15,0.22)_55%,rgba(7,9,15,0.78)_100%)]" />
        </>
      )}
    </div>
  );
}
