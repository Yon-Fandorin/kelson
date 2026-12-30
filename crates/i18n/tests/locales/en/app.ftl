# The product name, which every language keeps.
-brand = Kelson

tasks-left = { $count ->
    [one] One task left.
   *[other] { $count } tasks left.
}
greeting = Hello { $name } ({ $id }).
status-paid = Paid
status-shipped = Shipped
welcome = Welcome to { -brand }.

# `welcome-back` shows `signature`, so it takes the values of `signature`.
signature = sent by { $name }
welcome-back = Welcome back, { signature }.

role = { $role ->
    [admin] Administrator
   *[other] Member
}
total = Total: { NUMBER($amount, useGrouping: "true") }
rank = { NUMBER($place, useGrouping: "true") ->
    [1000] The thousandth.
   *[other] Number { NUMBER($place, useGrouping: "true") }.
}
serial = Serial { $serial }.
keyword = Type { $type }, gen { $gen }.
