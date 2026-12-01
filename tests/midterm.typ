#import "@preview/sortes:0.1.0": *

#show: sortes.with(
  bank: include "../bank.typ",
  lock: json("sortes.lock"),
  title: "Midterm",
  versions: 2,
  points: 20,
)

// sortes doesn't print anything but the questions; the page is yours.
#align(center)[
  #text(size: 1.6em, weight: "bold")[Midterm] \
  Version #version() #if solution() [· Solutions]
]

= Supervised Learning and Regression
#pick(<supervised-def>)
#draw(<regression>, 3)

= Maximum Likelihood and Classification
#draw(<classification>, 4, min: (compute: 1))

= Written
#pick(<normal-eq-derive>)
