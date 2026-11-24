workspace "Hot Sheet 2: ticket search and creation" "A focused, source-linked architecture sample" {
    model {
        developer = person "Developer" "Uses the web client or headless CLI"

        hs2 = softwareSystem "Hot Sheet 2" "Local ticket management across web, server, CLI, and shared Rust crates" {
            !docs context
            !adrs decisions
            web = container "Web client" "Searches and creates tickets" "TypeScript / Kerf"
            server = container "Server" "Hosts checkout ticket routes" "Rust / Axum"
            cli = container "CLI" "Runs ticket commands without a server" "Rust / Clap"
            store = container "Git ticket store" "Authoritative ticket files" "Markdown / Git"
            index = container "Local search index" "Disposable ticket projection" "SQLite / FTS5"
        }

        developer -> web "Uses" "Browser"
        developer -> cli "Runs" "Terminal"
        web -> server "Requests and creates tickets" "HTTP"
        server -> index "Queries and updates local rows" "Rust API"
        server -> store "Creates tickets through the selected local provider" "Rust API"
        cli -> index "Queries local rows" "Rust API"
        cli -> store "Creates tickets directly" "Rust API"

        webSearch = element "Web ticket search" "TypeScript feature" "Loads checkout ticket pages"
        webCreate = element "Web ticket workflow" "TypeScript feature" "Submits new tickets" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/clients/web/src/features/ticket-workflows.ts
        }
        webApi = element "Web API client" "TypeScript module" "Calls checkout ticket routes" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/clients/web/src/api.ts
        }
        serverList = element "Checkout listing route" "Rust module" "Merges bounded pages from linked sources" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-server/src/routes/checkouts/listing.rs
        }
        serverCreate = element "Ticket create route" "Rust module" "Creates a ticket in the selected source" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-server/src/routes/ticket_writes.rs
        }
        cliTickets = element "CLI ticket commands" "Rust module" "Lists and creates tickets headlessly" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-cli/src/dispatch/tickets.rs
        }
        checkoutPage = element "Checkout page merge" "Rust core module" "Orders pages across sources" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-ticketing/src/checkout_page.rs
        }
        ticketOps = element "Ticket operations" "Rust core module" "Creates Git-backed tickets" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-ticketing/src/ops.rs
        }
        sqliteIndex = element "Ticket index" "Rust core module" "Queries and updates searchable rows" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-index/src/lib.rs
        }
        fsStore = element "Filesystem store" "Rust core module" "Reads and writes ticket files" {
            url https://github.com/Small-Tale/hotsheet2/blob/c85634ec5/crates/hotsheet-ticketing/src/store.rs
        }

        webSearch -> webApi "Requests page" "TypeScript"
        webCreate -> webApi "Submits ticket" "TypeScript"
        webApi -> serverList "GET tickets" "HTTP"
        webApi -> serverCreate "POST tickets" "HTTP"
        serverList -> checkoutPage "Merges pages" "Rust"
        serverList -> sqliteIndex "Queries rows" "Rust"
        serverCreate -> ticketOps "Creates ticket" "Rust"
        cliTickets -> ticketOps "Creates ticket" "Rust"
        cliTickets -> sqliteIndex "Lists rows" "Rust"
        ticketOps -> fsStore "Writes file" "Rust"

        searchControl = element "Search tickets control" "UI action" "Opens and focuses the workspace search editor"
        searchFieldModel = element "SearchFieldModel" "Kerf state" "Owns typed text, filter chips, and suggestions"
        searchProjection = element "Search projection" "Client state" "Coalesces typing; publishes structural edits immediately"
        searchScheduler = element "Search scheduler" "Client effect" "Debounces the request and invalidates older generations"
        searchPage = element "Paged search request" "HTTP contract" "GET /checkouts/{checkout}/tickets with page_size and filters"
        searchResults = element "Result projection" "Client state" "Accepts the current page, match keys, cursor, warnings, and sidebar counts"

        searchControl -> searchFieldModel "Opens editor" "UI event"
        searchFieldModel -> searchProjection "Publishes edit" "Kerf signal"
        searchProjection -> searchScheduler "Schedules search" "Client state"
        searchScheduler -> searchPage "Fetches first page" "HTTP"
        searchPage -> searchResults "Returns rows and cursor" "JSON"
    }

    views {
        systemContext hs2 "Context" "The developer uses Hot Sheet 2 through two clients" {
            include *
            autoLayout lr
        }

        container hs2 "Runtime" "The five runtime and storage boundaries" {
            include *
            autoLayout lr
        }

        dynamic hs2 "WebSearch" "Search tickets in the web client" {
            developer -> web "Enters a search"
            web -> server "Requests a checkout page"
            server -> index "Queries local ticket rows"
            server -> web "Returns rows, cursor, counts, and source errors"
            web -> developer "Displays current matching rows"
            autoLayout lr
        }

        custom "SearchConcepts" "Client search state and request concepts" {
            include searchControl searchFieldModel searchProjection searchScheduler searchPage searchResults
            autoLayout lr 300 200
        }

        dynamic hs2 "CliCreate" "Create a ticket without the server" {
            developer -> cli "Runs hotsheet-cli new"
            cli -> store "Writes the ticket file"
            autoLayout lr
        }

        custom "SearchCode" "Source modules for web ticket search" {
            include webSearch webApi serverList checkoutPage sqliteIndex
            autoLayout lr 300 200
        }

        custom "CreateCode" "Source modules for ticket creation" {
            include webCreate webApi serverCreate cliTickets ticketOps fsStore
            autoLayout lr 300 200
        }

        styles {
            element "Element" {
                width 320
                height 190
                fontSize 20
                background #f1f5f9
                color #172033
                stroke #64748b
            }
            element "Person" {
                background #dbeafe
            }
            element "Software System" {
                background #d7e8dc
            }
            relationship "Relationship" {
                color #475569
                fontSize 17
                width 150
                style solid
            }
        }
    }

    configuration {
        scope softwaresystem
    }
}
