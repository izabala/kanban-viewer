//! Domain models for a Kanban board.

/// Status of a card within the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardStatus {
    Todo,
    InProgress,
    Done,
}

impl CardStatus {
    /// Returns a human-readable representation of the status.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Todo => "Todo",
            Self::InProgress => "In Progress",
            Self::Done => "Done",
        }
    }
}

/// Key-value metadata attached to a card (e.g. `"Type": "Feature"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMetadata {
    pub key: String,
    pub value: String,
}

impl CardMetadata {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// Represents a single task or card on the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: Option<String>,
    pub title: String,
    pub status: CardStatus,
    pub metadata: Vec<CardMetadata>,
}

impl Card {
    /// Creates a new basic card without metadata.
    pub fn new(id: Option<String>, title: impl Into<String>, status: CardStatus) -> Self {
        Self {
            id,
            title: title.into(),
            status,
            metadata: Vec::new(),
        }
    }

    /// Appends a metadata entry to the card.
    pub fn add_metadata(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.metadata.push(CardMetadata::new(key, value));
    }
}

/// Represents a column grouping cards (e.g. `"Backlog"`, `"In Progress"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub cards: Vec<Card>,
}

impl Column {
    /// Creates a new empty column with the given name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            cards: Vec::new(),
        }
    }

    /// Appends a card to the end of the column.
    pub fn add_card(&mut self, card: Card) {
        self.cards.push(card);
    }
}

/// Represents a complete Kanban board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub title: String,
    pub columns: Vec<Column>,
}

impl Board {
    /// Creates a new empty board with a title.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            columns: Vec::new(),
        }
    }

    /// Appends a column to the board.
    pub fn add_column(&mut self, column: Column) {
        self.columns.push(column);
    }

    /// Counts the total number of cards across all columns.
    pub fn total_cards(&self) -> usize {
        self.columns.iter().map(|col| col.cards.len()).sum()
    }

    /// Generates the next unused sequential card ID (e.g., `TSK-021`) based on existing IDs.
    pub fn next_card_id(&self) -> String {
        let mut existing = std::collections::HashSet::new();
        let mut best_prefix = String::from("TSK-");
        let mut best_width = 3usize;
        let mut max_num = 0u64;

        for card in self.columns.iter().flat_map(|col| col.cards.iter()) {
            let Some(id) = card.id.as_deref() else {
                continue;
            };
            let trimmed = id.trim();
            if trimmed.is_empty() {
                continue;
            }
            existing.insert(trimmed.to_string());

            let digit_start = trimmed
                .char_indices()
                .rev()
                .take_while(|(_, ch)| ch.is_ascii_digit())
                .last()
                .map(|(idx, _)| idx);

            if let Some(start) = digit_start {
                let prefix = &trimmed[..start];
                let digits = &trimmed[start..];
                if let Ok(num) = digits.parse::<u64>()
                    && num >= max_num
                {
                    max_num = num;
                    if !prefix.is_empty() {
                        best_prefix = prefix.to_string();
                    }
                    best_width = best_width.max(digits.len());
                }
            }
        }

        let mut candidate_num = max_num + 1;
        loop {
            let candidate = format!("{best_prefix}{candidate_num:0best_width$}");
            if !existing.contains(&candidate) {
                return candidate;
            }
            candidate_num += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_card_id_defaults_and_increments_sequentially() {
        let mut board = Board::new("Test");
        let mut col = Column::new("Backlog");
        assert_eq!(board.next_card_id(), "TSK-001");

        col.add_card(Card::new(Some("TSK-001".into()), "One", CardStatus::Todo));
        col.add_card(Card::new(Some("TSK-019".into()), "Two", CardStatus::Todo));
        board.add_column(col);

        assert_eq!(board.next_card_id(), "TSK-020");
    }
}
