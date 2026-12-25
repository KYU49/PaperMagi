//! 引用文献の一覧から、取り込み済みの論文を探す。

use super::Library;
use crate::{
    Error, Result,
    cited::{self, Citation, Cited},
    metadata::HttpClient,
    model::{Biblio, Paper},
};

impl Library {
    /// 引用文献が指す論文を探す。取り込み済みなら、通信しない。
    ///
    /// `known` は前に見つけた書誌情報。渡すと、取り込み済みかだけを調べ直す。
    pub async fn find_cited(
        &self,
        http: &dyn HttpClient,
        text: &str,
        known: Option<Biblio>,
    ) -> Result<Cited> {
        let citation = Citation::new(text);
        let mut paper = self.owned(&citation).await?;
        let mut biblio = paper.as_ref().map(|p| p.biblio.clone());
        if paper.is_none() {
            biblio = match known {
                Some(b) => Some(b),
                None => cited::find(http, text).await?,
            };
        }
        if let (None, Some(b)) = (&paper, &biblio) {
            // 書誌情報が分かって初めて、同じ論文だと分かることがある
            let same = |o: &Biblio| {
                (b.doi.is_some() && o.doi == b.doi) || (b.pmid.is_some() && o.pmid == b.pmid)
            };
            let found = self.cache().find_duplicates(b, None, None)?;
            for (id, _) in found {
                paper = paper.or(self.present(id).await?.filter(|p| same(&p.biblio)));
            }
        }
        Ok(Cited {
            biblio,
            paper: paper.map(Box::new),
        })
    }

    async fn owned(&self, citation: &Citation) -> Result<Option<Paper>> {
        let ids = self.cache().cited_candidates(citation)?;
        for id in ids {
            if let Some(p) = self.present(id).await?.filter(|p| citation.is(&p.biblio)) {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    /// ゴミ箱になく、統合もされていない論文。
    async fn present(&self, id: uuid::Uuid) -> Result<Option<Paper>> {
        match self.repo.paper(id).await {
            Ok(p) => Ok(Some(p).filter(|p| p.deleted_at.is_none() && p.merged_into.is_none())),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
