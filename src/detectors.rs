//! The detectors. Each takes a [`Case`](crate::case::Case) and answers with a
//! verdict, or `None` when it has no objection. The core decides their order.

pub(crate) mod d1;
pub(crate) mod d2;
pub(crate) mod d3;
pub(crate) mod d4;
pub(crate) mod d5;
pub(crate) mod d6a;
pub(crate) mod d7;
