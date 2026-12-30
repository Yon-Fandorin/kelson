-brand = Kelson

tasks-left = 할 일이 { $count }개 남았습니다.
greeting = 안녕하세요, { $name }님({ $id }).
status-paid = 결제 완료
status-shipped = 배송 중
welcome = { -brand }에 오신 것을 환영합니다.

signature = { $name } 보냄
welcome-back = 다시 오셨군요. { signature }.

role = { $role ->
    [admin] 관리자
   *[other] 회원
}
total = 합계: { NUMBER($amount, useGrouping: "true") }
rank = { NUMBER($place, useGrouping: "true") ->
    [1000] 천 번째입니다.
   *[other] { NUMBER($place, useGrouping: "true") }번째입니다.
}
serial = 일련번호 { $serial }.
keyword = 종류 { $type }, 세대 { $gen }.
