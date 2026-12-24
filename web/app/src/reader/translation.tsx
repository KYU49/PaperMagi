// 訳文を、原文の段落の位置に重ねて表示する。

import { useMemo } from "preact/hooks";
import type { Box } from "../api";
import { rectToView } from "./geometry";
import type { Reader } from "./reader";

/** 訳文の行の高さ（文字の大きさに対する比）。訳文が短ければ、空きを埋めるように広げる。 */
const LINE_HEIGHT = [1.4, 1.75];
/** 原文の文字が端からはみ出して見えないように、広げて隠す幅（pt）。 */
const MARGIN = 1;
/** 測るときの拡大率。小さい文字は、ブラウザが幅を丸めるため。 */
const MEASURE = 10;

let ruler: HTMLElement | undefined;

/** 幅 `width` で折り返したときの行の数。 */
function countLines(text: string, width: number, size: number, bold: boolean): number {
  if (!ruler) {
    ruler = document.createElement("div");
    ruler.className = "ruler";
    document.body.append(ruler);
  }
  const line = 20 * MEASURE;
  Object.assign(ruler.style, {
    // 拡大したときに計算より広くなることがあるので、少し余裕を持たせる
    width: `${width * 0.985 * MEASURE}px`,
    fontSize: `${size * MEASURE}px`,
    lineHeight: `${line}px`,
    fontWeight: bold ? "700" : "400",
  });
  ruler.textContent = text;
  return Math.max(Math.round(ruler.offsetHeight / line), 1);
}

/** 高さ `height` に収まる、文字の大きさと行の高さ。 */
function fit(text: string, [, , width, height]: Box, max: number, bold: boolean) {
  const min = Math.max(max * 0.6, 5);
  let size = max;
  let count = countLines(text, width, size, bold);
  while (size > min && count * size * LINE_HEIGHT[0] > height + 2 * MARGIN) {
    size -= 0.25;
    count = countLines(text, width, size, bold);
  }
  const line = Math.min(Math.max(height / count, size * LINE_HEIGHT[0]), size * LINE_HEIGHT[1]);
  return { size, line };
}

export function Translation({ reader, index }: { reader: Reader; index: number }) {
  const t = reader.shownTranslation.value;
  if (!t) return null;
  return (
    <>
      {t.paragraphs.map((p, i) =>
        reader.translates(i)
          ? p.parts.map(
              (part, n) =>
                part.page === index + 1 && (
                  <Part
                    key={`${i}-${n}`}
                    box={rectToView(reader.pdf.value!.pages[index], part.rect)}
                    text={part.text}
                    size={p.size}
                    bold={p.size > t.heading}
                    only={p.parts.length === 1}
                    scale={reader.layout.value.scale}
                  />
                ),
            )
          : null,
      )}
    </>
  );
}

function Part(props: {
  box: Box;
  text: string;
  size: number;
  bold: boolean;
  /** 1つの枠に収まっている段落。 */
  only: boolean;
  scale: number;
}) {
  const { box, text, size: max, bold, only, scale } = props;
  const [x, y, w, h] = box;
  // 1行の見出しは、右に空きがあるので折り返さない
  const single = only && h < 1.7 * max;
  const { size, line } = useMemo(() => {
    if (!single) return fit(text, box, max, bold);
    const size = Math.min(max, h * 0.95);
    return { size, line: size * LINE_HEIGHT[0] };
  }, [text, w, h, max, bold, single]);
  const width = (w + 2 * MARGIN) * scale;
  return (
    <div
      class="translated"
      style={{
        left: (x - MARGIN) * scale,
        top: (y - MARGIN) * scale,
        minWidth: width,
        width: single ? undefined : width,
        minHeight: (h + 2 * MARGIN) * scale,
        padding: `0 ${MARGIN * scale}px`,
        whiteSpace: single ? "nowrap" : undefined,
        fontWeight: bold ? 700 : 400,
        fontSize: size * scale,
        lineHeight: `${line * scale}px`,
      }}
    >
      {text}
    </div>
  );
}
