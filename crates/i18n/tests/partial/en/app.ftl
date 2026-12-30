color = Color
size = Size
label = { $count ->
    [one] One { color }
   *[other] { $count } x { color }
}
