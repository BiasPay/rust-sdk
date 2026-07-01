//! Cursor-based pagination.

use serde::de::DeserializeOwned;

use crate::client::Client;
use crate::error::Error;

/// One page of a list response.
#[derive(Debug, Clone, serde::Deserialize)]
#[non_exhaustive]
pub struct Page<T> {
    /// Always `"list"`.
    #[serde(default)]
    pub object: String,
    /// Whether more items exist beyond this page.
    pub has_more: bool,
    /// The items in this page.
    pub items: Vec<T>,
}

impl<T> Page<T> {
    /// The items in this page.
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// Consume the page, yielding its items.
    pub fn into_items(self) -> Vec<T> {
        self.items
    }
}

/// A handle that fetches successive pages of a list endpoint, following the
/// `starting_after` cursor until `has_more` is false.
///
/// Built by the generated `*_paginate` methods. Use [`Paginator::pages`] for a
/// page-at-a-time stream or [`Paginator::items`] for a flattened item stream.
pub struct Paginator<T> {
    client: Client,
    method: &'static str,
    /// Resolved path with path params already substituted.
    path: String,
    /// Base query pairs (limit/filters/expand), minus the cursor.
    base_query: Vec<(String, String)>,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned + 'static> Paginator<T> {
    pub(crate) fn new(
        client: Client,
        method: &'static str,
        path: String,
        base_query: Vec<(String, String)>,
    ) -> Self {
        Self {
            client,
            method,
            path,
            base_query,
            _marker: std::marker::PhantomData,
        }
    }

    /// Stream pages until exhausted.
    pub fn pages(self) -> impl futures::Stream<Item = Result<Page<T>, Error>> {
        // State carries the next cursor and whether iteration is finished.
        struct State {
            client: Client,
            method: &'static str,
            path: String,
            base_query: Vec<(String, String)>,
            cursor: Option<String>,
            done: bool,
        }

        let state = State {
            client: self.client,
            method: self.method,
            path: self.path,
            base_query: self.base_query,
            cursor: None,
            done: false,
        };

        futures::stream::unfold(state, |mut state| async move {
            if state.done {
                return None;
            }
            let mut query = state.base_query.clone();
            if let Some(cursor) = &state.cursor {
                query.push(("starting_after".to_owned(), cursor.clone()));
            }
            // Fetch as raw JSON so we can read the last item's id for the cursor.
            let raw: Result<Page<serde_json::Value>, Error> = state
                .client
                .request_page_raw(state.method, state.path.clone(), query)
                .await;

            match raw {
                Ok(page) => {
                    state.cursor = page
                        .items
                        .last()
                        .and_then(|v| v.get("id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                    if !page.has_more || state.cursor.is_none() {
                        state.done = true;
                    }
                    // Deserialize items into T now that the cursor is captured.
                    let typed: Result<Vec<T>, Error> = page
                        .items
                        .into_iter()
                        .map(|v| serde_json::from_value(v).map_err(Error::from))
                        .collect();
                    let item = typed.map(|items| Page {
                        object: page.object,
                        has_more: page.has_more,
                        items,
                    });
                    Some((item, state))
                }
                Err(e) => {
                    state.done = true;
                    Some((Err(e), state))
                }
            }
        })
    }

    /// Stream individual items across all pages (the ergonomic default).
    pub fn items(self) -> impl futures::Stream<Item = Result<T, Error>> {
        use futures::StreamExt;
        self.pages()
            .flat_map(|page| match page {
                Ok(p) => futures::stream::iter(
                    p.items.into_iter().map(Ok).collect::<Vec<_>>(),
                )
                .left_stream(),
                Err(e) => futures::stream::iter(vec![Err(e)]).right_stream(),
            })
    }
}
