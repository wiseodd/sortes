#import "@preview/sortes:0.1.0": *

// A question is #q(<id>)[...]: the stem, then one of
// - a "-" list of choices, the right one wrapped in #correct[...]
//   (several #correct choices make it multi-select),
// - #blank[...]: answered on one line,
// - #answer[...]: answered in a box.
// A heading with a label is a section that exams can draw from.

= Supervised Learning and Regression <regression>

#q(<supervised-def>)[
  What is supervised learning?
  - Minimizing a function given data $cal(D) = {bold(x)_n}_(n=1)^N$
  - Analyzing data $cal(D) = {(bold(x)_n, y_n)}_(n=1)^N$
  - #correct[Approximating the function $bold(x) |-> y$ from data $cal(D) = {(bold(x)_n, y_n)}_(n=1)^N$]
  - Learning without labels
]

#q(<squared-error>, kind: "compute")[
  Given $N$ data points, which of the following is the squared error?
  - $1/2 sum_(n=1)^N (y_n^2 - f(bold(x)_n; bold(theta)))^2$
  - #correct[$1/2 sum_(n=1)^N (y_n - f(bold(x)_n; bold(theta)))^2$]
  - $(sum_(n=1)^N y_n - f(bold(x)_n; bold(theta)))^2$
  - $1/2 (sum_(n=1)^N y_n - f(bold(x)_n; bold(theta)))^2$
]

#q(<linear-meaning>)[
  What does it mean to be linear in linear regression?
  - The input features are linear combinations of the outputs
  - The input features are linear
  - The regression function is linear in the input features
  - #correct[The regression function is linear in the parameters]
]

#q(<outlier-fix>)[
  You train linear regression with the squared error and notice that a handful of extreme outliers dominate the fit. A principled fix is to:
  - Remove the bias term from the model
  - Increase the learning rate
  - Switch to logistic regression
  - #correct[Replace the Gaussian likelihood with a Laplace likelihood]
  #why[Absolute errors grow linearly, so outliers pull less on the fit.]
]

#q(<bias-trick>, kind: "compute")[
  Which of the following describes the bias trick?
  - #correct[$[x_1, ..., x_N, 1]^top$]
  - $[x_1, ..., x_N]^top + 1$
  - $[x_1, ..., x_N]^top + bold(b)$
  - $[x_1, ..., x_N, b]^top$
]

#q(<normal-eq-purpose>)[
  The normal equation is used in linear regression to:
  - Obtain the optimal loss function
  - #correct[Obtain the optimal parameter]
  - Obtain the optimal feature
  - Obtain the optimal output
]

#q(<normal-eq-cost>)[
  The normal equation is $bold(theta)^* = (hat(bold(X))^top hat(bold(X)))^(-1) hat(bold(X))^top bold(y)$. What is its computational limitation?
  - Only works when $y in {0, 1}$
  - Requires iterative gradient descent
  - #correct[Matrix inversion is expensive]
  - The computation does not converge
]

#q(<normal-eq-derive>, points: 4)[
  Derive the normal equation for linear regression with the squared error.
  #answer(height: 5cm)[Set $nabla_bold(theta) 1/2 norm(hat(bold(X)) bold(theta) - bold(y))^2 = hat(bold(X))^top (hat(bold(X)) bold(theta) - bold(y)) = 0$ and solve: $bold(theta)^* = (hat(bold(X))^top hat(bold(X)))^(-1) hat(bold(X))^top bold(y)$.]
]

#q(<normal-eq-shape>)[
  $hat(bold(X))$ has $N$ rows and $D$ columns. What is the shape of $hat(bold(X))^top hat(bold(X))$?
  #blank(expect: [a *shape*])[$D times D$]
]

= Maximum Likelihood and Classification <classification>

#q(<likelihood-def>)[
  What is a likelihood function?
  - The probability of the parameters given the data
  - The function that maps data to parameters
  - #correct[The probability of the data given the parameters]
  - The function that maps parameters to data
]

#q(<mle-def>)[
  MLE selects $bold(theta)^*$ by:
  - Finding the $bold(theta)$ with the smallest norm $norm(bold(theta))_2$
  - #correct[Finding the $bold(theta)$ under which $cal(D)$ is most probable]
  - Averaging all possible parameter values
  - Minimizing the number of misclassified training points
]

#q(<logit>)[
  In logistic regression, $f(bold(x); bold(theta)) = bold(theta)^top phi.alt(bold(x))$ is called the:
  - #correct[Logit]
  - Sigmoid
  - Likelihood
  - Decision boundary
]

#q(<sigmoid-value>, kind: "compute")[
  What is $sigma(0)$ for the logistic sigmoid $sigma(z) = 1 / (1 + e^(-z))$?
  - $0$
  - #correct[$1/2$]
  - $1$
  - $e^(-1)$
]

#q(<bce-mle>)[
  Minimizing the binary cross-entropy loss is equivalent to:
  - Minimizing the squared error
  - #correct[Maximizing a Bernoulli likelihood]
  - Maximizing a Gaussian likelihood
  - Minimizing the number of misclassifications
]

#q(<boundary-shape>)[
  The decision boundary of logistic regression is:
  - #correct[Linear in the features $phi.alt(bold(x))$]
  - Always linear in $bold(x)$
  - A sigmoid curve
  - Quadratic in $bold(theta)$
]

#q(<multiclass-output>, kind: "compute")[
  A softmax classifier has 3 classes and outputs the logits $(0, 0, 0)$. Which of these are true?
  - #correct[Every class has probability $1/3$]
  - The predicted class is undefined
  - #correct[The probabilities sum to $1$]
  - Every class has probability $0$
]
