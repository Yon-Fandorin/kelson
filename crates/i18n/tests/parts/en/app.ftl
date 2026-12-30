# The messages that `tests/parts.rs` takes apart, one or a few for each rule of the parts.

-brand = Kelson
-boxed = [{ $count }]
-shows = { $shown }

choice = Files: { $count ->
    [one] one of { $total }
   *[other] { $count } of { $total }
} left.
only-chooses = { $count ->
    [one] One task left.
   *[other] Tasks left.
}
grouped = Total: { NUMBER($amount, useGrouping: "true") } won
plain = Total: { NUMBER($amount) } won

# `NUMBER` around braces, a reference and a term that show a value alone.
raw-amount = { $amount }
wrapped = { NUMBER({ $amount }, useGrouping: "true") }, { NUMBER(raw-amount, useGrouping: "true") }, { NUMBER(-shows(shown: NUMBER($amount)), useGrouping: "true") }, { NUMBER({ NUMBER($amount, useGrouping: "true") }, useGrouping: "true") }
# `NUMBER` around a value and words, which it can only group as one string of digits.
-thousands = { $n }000
mixed = Year { NUMBER(-thousands(n: NUMBER($amount)), useGrouping: "true") }.
fixed = Words alone.

badge = Inbox { -boxed(count: NUMBER($n)) }
fixed-badge = Inbox { -boxed(count: 5) } of { $total }
subject = { $name }'s box
title = Open { subject }.
twice = { $name } and { $name } again
beside = { $first }{ $second }
order = { $user } moved { $file }.
echo = Value: { $name }.
names = { $user-name } has { $type }.

# Literal text from every place that a text can come from, with no value between.
joined = A { -brand } B { "C" }{ "" } D { $n ->
    [0] none
   *[other] E
} F { NUMBER("1234567", useGrouping: "true") } G
# Characters that the compiled form marks its pieces with, which it escapes in words.
control = a{ "\u0001" }b{ $n ->
    [one] { "\u0000" }
   *[other] { "\u0008" }
}c
# A grouped text that turns out empty while the program runs.
hollow = { $first }{ NUMBER({ $flag ->
    [on] { "" }
   *[off] { "" }
}, useGrouping: "true") }{ $second }
