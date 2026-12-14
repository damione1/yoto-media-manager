/**
 * Per-page computed data for everything under src/.
 *
 * `t` is the locale bundle the templates read (`t.hero.title`, `t.mock.…`).
 * It is computed in JS rather than in front matter: a front-matter `{{ … }}`
 * would hand the template a stringified object, not the object.
 */
export default {
  eleventyComputed: {
    t: (data) => (data.loc && data.loc.code === "fr" ? data.fr : data.en),
    pageTitle: (data) => {
      const t = data.loc && data.loc.code === "fr" ? data.fr : data.en;
      if (!t) return "";
      if (data.isContact) return data.contact[data.loc.code].title;
      if (data.isDocs) return `${data.title} · ${t.meta.docsSuffix}`;
      if (data.isLegal) return `${data.title} · ${data.site.name}`;
      if (data.is404) return t.meta.notFoundTitle;
      return t.meta.title;
    },
  },
};
