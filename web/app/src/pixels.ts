// 部品の `style` に書いた数値を、ピクセルとして扱う（Preact 11は単位を付けない）。

import { options } from "preact";

/** 単位の付かないもの。 */
const UNITLESS = new Set(["fontWeight"]);

const before = options.vnode;
options.vnode = (vnode) => {
  const props = vnode.props as { style?: unknown };
  const { style } = props;
  if (typeof vnode.type === "string" && style && typeof style === "object") {
    props.style = Object.fromEntries(
      Object.entries(style).map(([name, value]) => [
        name,
        typeof value === "number" && !UNITLESS.has(name) ? `${value}px` : value,
      ]),
    );
  }
  before?.(vnode);
};
