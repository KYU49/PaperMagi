// http:// で開かれたら、https:// に移す。HTTPでは、ブラウザがフォルダの読み書きを許さない。
export default {
  fetch(request, env) {
    const url = new URL(request.url);
    if (url.protocol === "http:") {
      url.protocol = "https:";
      return Response.redirect(url.href, 301);
    }
    return env.ASSETS.fetch(request);
  },
};
