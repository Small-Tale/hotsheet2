workspace extends workspace.dsl {
    model {
        queryCache = element "Search result cache" "Proposed Rust module" "Hypothetical cache in the web search path"
        serverList -> queryCache "Checks cache" "Rust"
        queryCache -> sqliteIndex "Misses query index" "Rust"
    }

    views {
        custom "ProposalSearchCode" "Hypothetical cache added to web ticket search" {
            include webSearch webApi serverList checkoutPage queryCache sqliteIndex
            autoLayout lr 300 200
        }
    }
}
