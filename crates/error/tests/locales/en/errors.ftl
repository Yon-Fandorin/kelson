order-not_found = Order { $id } not found
    .help = Check the order number.
order-not--found = Hyphenated
code---404 = Number
order-qty_too_large = At most { $max }.
    .help = Lower the quantity.

kelson-draining = The server is going away.
kelson-rate_limited =
    .help = Slow down.

-share = { $n ->
    [1.5] one and a half
   *[other] some
    }
order-share = { -share(n: 1.5) }

order-count = {
    NUMBER($count, useGrouping: "true") ->
        [1234] exact match
        [1.5] fractional match
        [0] empty
        [one] one item
       *[other] { NUMBER($count, useGrouping: "true") } items
    }
order-id = ID { $id } on port { $port }
order-price = { NUMBER($price, useGrouping: "true") }

order-blocked = { $retryable } { $items } { $limits } { $names } { $big } { $ratio } { $owner }
    .help = { $retryable ->
        [true] retry { NUMBER($items, useGrouping: "true") }
       *[false] stop
        }
order-item = { $strict } { $allowed }
order-gap = note { $note }
